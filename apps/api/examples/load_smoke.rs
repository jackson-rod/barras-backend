//! The load smoke of the realtime gateway (BAR-5 spec §9): one `barras-api` node, on a Valkey of
//! its own, holds 10,000 websockets. `just load-smoke` runs it, by hand and every night on CI,
//! never in `just verify` nor in a pull request's CI (spec §3.4):
//!
//! ```text
//! cargo run --release -p barras-api --example load_smoke [-- <connections>]
//! ```
//!
//! It starts a Valkey container from the testkit, then the node: this same program, started again
//! as `load_smoke node <valkey url> <users>`, in a process of its own, so that the resident memory
//! it records is the node's alone. The node is the app `build_app` wires, served by `serve` as the
//! binary serves it, with two differences in its wiring. Its verifier knows one token for each of
//! its users, since the binary refuses every token until BAR-15 (spec §3.3). And its limit on
//! connections lets every one in, since every socket comes from `127.0.0.1`, and the limit of the
//! binary, 30 upgrades a minute per address, in Valkey and on the node alone when Valkey cannot
//! answer, would refuse the 31st. Nor is it the binary as deployed: an example builds against the
//! dev-dependencies of `barras-api`, so the node carries their features too, such as
//! `barras-kernel`'s `testing` and hyper-util's `http2` and `server-auto`, which the release build
//! of `just build` leaves out (ADR-0030).
//!
//! Then it:
//!
//! 1. waits for the node's subscription to Valkey, without which the gateway lets no socket in;
//! 2. opens `<connections>` websockets, 10,000 unless told otherwise, each of a user of its own,
//!    since a node takes 8 of one user, with at most 256 handshakes in flight, since macOS's
//!    `somaxconn` is 128 (BAR-5 plan, appendix A.8). Each sends `auth`, its one message, well
//!    inside the 64 a client may send at once, and waits for `ready`;
//! 3. holds them, each read without pause, as an app reads its socket, so that every ping of the
//!    gateway is answered;
//! 4. appends a user event for a sample of 100 users through the Valkey adapter, as a producer
//!    does, and checks that each reaches its user's socket;
//! 5. records the node's resident memory, at rest and with the sockets held;
//! 6. sends the node SIGTERM: every socket must get `Close(1001)`, and the node must exit with
//!    status 0. The node closes first, so the sockets left in TIME_WAIT are on its port, and the
//!    next run can start at once.
//!
//! Both processes raise their open-files limit as far as the system lets them. It prints one
//! summary, and exits with status 1 when any step failed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // run as a test is: a socket's task panics on its first failure, counted by the summary
#![allow(clippy::print_stdout, clippy::print_stderr)] // a tool run by hand and nightly: what it prints is its report

use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::panic;
use std::process::{Command, ExitCode, Output};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_http::bind;
use barras_adapter_realtime::{ConnectDecision, ConnectLimiter, PATH, PortError};
use barras_adapter_redis::{EventLog, UserEvent, Valkey, ValkeyUrl};
use barras_api::{Dependencies, build_app, serve};
use barras_bootstrap::{
    AppEnv, LogLevel, ShutdownSignal, build_runtime, init_logging, install_panic_hook,
    report_failure, report_usage, with_sources,
};
use barras_kernel::{Entitlements, FixedTokens, Principal, Role, SessionId, UserId};
use barras_testkit::process::{BinaryCommand, RunningBinary, address_in, describe, is_listening};
use barras_testkit::{Close, ConnectError, Received, ValkeyContainer, WebSocketClient};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::Semaphore;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::{Id, JoinError, JoinSet};
use tokio::time::{Instant, sleep, timeout, timeout_at};

const USAGE: &str = "\
usage: load_smoke [<connections>]            open 10,000 websockets, or <connections>, on one node
       load_smoke node <valkey url> <users>  serve the node of a run, which the run starts itself";

/// How many websockets a run opens unless told otherwise: what one node must hold (spec §1).
const CONNECTIONS: usize = 10_000;

/// The most handshakes in flight. macOS's `somaxconn` of 128 caps the node's backlog: with every
/// handshake started at once, 845 of 10,000 were reset, and with 64 to 1,024 in flight none were
/// (BAR-5 plan, appendix A.8).
const HANDSHAKES_IN_FLIGHT: usize = 256;

/// How many users get an event of the sample.
const SAMPLE: usize = 100;

/// The type of the sample's events: a user event's, which a producer names.
const SAMPLE_TYPE: &str = "smoke.sample";

/// The files each process opens besides its websockets: its standard streams, the node's
/// listeners and its connections to Valkey, the run's to Valkey and to Docker.
const SPARE_FILES: u64 = 256;

/// Where the node listens: a port of `127.0.0.1` that the system picks.
const LOOPBACK: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// How long the node may take to start, to subscribe to Valkey, or to exit after SIGTERM: far
/// longer than any of them takes.
const NODE_PATIENCE: Duration = Duration::from_secs(30);

/// How long one websocket may take to upgrade.
const UPGRADE_LIMIT: Duration = Duration::from_secs(30);

/// How long one websocket may wait for `ready` after its `auth`: the gateway's handshake has 5
/// seconds.
const READY_LIMIT: Duration = Duration::from_secs(10);

/// How long every websocket together may take to be answered `ready`.
const OPEN_LIMIT: Duration = Duration::from_secs(180);

/// How long the sample's events may take to reach their sockets, once appended.
const SAMPLE_LIMIT: Duration = Duration::from_secs(10);

/// How long the sockets are held once open and the sample delivered, before the node's memory is
/// read: what the handshakes left behind is gone by then (BAR-5 plan, appendix A.5).
const SETTLE: Duration = Duration::from_secs(3);

/// How long a held socket waits for its next frame: longer than any run.
const HOLD_LIMIT: Duration = Duration::from_secs(30 * 60);

/// How long every socket together may take to end after SIGTERM: the node gives them 10 seconds
/// at most.
const CLOSE_LIMIT: Duration = Duration::from_secs(30);

/// How many lines the node logged at `WARN` or `ERROR` a failed run prints.
const NODE_LINES_SHOWN: usize = 20;

tokio::task_local! {
    /// Set inside the task of each websocket, whose panics the summary counts.
    static SOCKET: ();
}

fn main() -> ExitCode {
    // Read lossily, as the binary reads its own: an argument that is not Unicode is just a
    // command line this program does not know.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => smoke(CONNECTIONS),
        [connections] => match connections.parse() {
            Ok(connections) if connections > 0 => smoke(connections),
            _ => report_usage(&USAGE),
        },
        ["node", valkey_url, users] => match users.parse() {
            Ok(users) => node(valkey_url, users),
            Err(_) => report_usage(&USAGE),
        },
        _ => report_usage(&USAGE),
    }
}

/// The soft limit on open files, raised as far as the system lets it: to the hard limit, and on
/// macOS to `kern.maxfilesperproc` (BAR-5 plan, appendix A.8). Each websocket takes a file, and
/// `rlimit` raises it through a safe API, since `unsafe` is forbidden.
fn open_files() -> io::Result<u64> {
    rlimit::increase_nofile_limit(u64::MAX)
}

/// The id of user `index`, the same in the run and in its node, which never tell each other
/// their users: each run has a Valkey of its own, so no two runs share a user's stream.
fn user_of(index: usize) -> UserId {
    UserId::parse(&format!("00000000-0000-7000-8000-{index:012x}"))
        .expect("an index below 2^48 makes a UUID")
}

/// The session the token of user `index` names.
fn session_of(index: usize) -> SessionId {
    SessionId::parse(&format!("00000000-0000-7000-9000-{index:012x}"))
        .expect("an index below 2^48 makes a UUID")
}

/// The token of user `index`, which the node's verifier knows.
fn token_of(index: usize) -> String {
    format!("load-smoke-{index}")
}

// The node.

/// Lets every connection in. Every socket of a run comes from `127.0.0.1`, which the limit of the
/// binary, 30 upgrades a minute per address, would refuse from the 31st.
struct AdmitEveryConnection;

#[async_trait]
impl ConnectLimiter for AdmitEveryConnection {
    async fn check(&self, _peer: IpAddr) -> Result<ConnectDecision, PortError> {
        Ok(ConnectDecision::Allowed)
    }
}

/// A verifier that knows the token of each of `users` users, for a day, longer than any run.
fn tokens(users: usize) -> FixedTokens {
    let expires_at = OffsetDateTime::now_utc() + time::Duration::days(1);
    (0..users).fold(FixedTokens::new(), |tokens, index| {
        let principal = Principal {
            user_id: user_of(index),
            session_id: session_of(index),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at,
            signed_in_at: None,
        };
        tokens.with(token_of(index), principal)
    })
}

/// Serves the node of a run, on the Valkey at `valkey_url`, for `users` users, until SIGTERM, on
/// the runtime the binary serves on.
fn node(valkey_url: &str, users: usize) -> ExitCode {
    let open_files = match open_files() {
        Ok(limit) => limit,
        Err(error) => return report_failure(&format!("the open-files limit: {error}")),
    };
    let runtime = match build_runtime() {
        Ok(runtime) => runtime,
        Err(error) => return report_failure(&with_sources(&error)),
    };
    match runtime.block_on(serve_node(valkey_url, users, open_files)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => report_failure(&failure),
    }
}

/// What the binary does once configured, on the app the node's dependencies wire: its logs in
/// JSON, one object per line, as any environment but `local` writes them, then the app served on
/// two ports of `127.0.0.1` until SIGTERM. Its `listening` line also gives its process id, whose
/// memory the run reads, and its open-files limit.
async fn serve_node(valkey_url: &str, users: usize, open_files: u64) -> Result<(), String> {
    init_logging(AppEnv::Staging, LogLevel::Info).map_err(whole)?;
    install_panic_hook();
    let valkey = Valkey::new(&ValkeyUrl::parse(valkey_url).map_err(whole)?).map_err(whole)?;
    let dependencies = Dependencies {
        verifier: Arc::new(tokens(users)),
        valkey: Some(valkey),
        connect_limiter: Some(Arc::new(AdmitEveryConnection)),
        ..Dependencies::offline().map_err(whole)?
    };
    let app = build_app(dependencies).map_err(whole)?;
    let mut signal = ShutdownSignal::install().map_err(whole)?;
    let public = bind("public", LOOPBACK).await.map_err(whole)?;
    let internal = bind("internal", LOOPBACK).await.map_err(whole)?;
    let public_addr = public.local_addr().map_err(whole)?;
    let internal_addr = internal.local_addr().map_err(whole)?;
    let pid = std::process::id();
    tracing::info!(%public_addr, %internal_addr, pid, open_files, users, "listening");
    let shutdown = async move {
        signal.recv().await;
        tracing::info!("shutting down");
    };
    serve(app, public, internal, shutdown)
        .await
        .map_err(whole)?;
    tracing::info!("stopped");
    Ok(())
}

/// `error` written out whole, its sources included.
fn whole(error: impl Error + 'static) -> String {
    with_sources(&error)
}

// The run.

/// Runs the smoke with `connections` websockets, prints its summary, and answers whether it
/// passed.
fn smoke(connections: usize) -> ExitCode {
    let open_files = match open_files() {
        Ok(limit) => limit,
        Err(error) => return report_failure(&format!("the open-files limit: {error}")),
    };
    let needed = u64::try_from(connections)
        .unwrap_or(u64::MAX)
        .saturating_add(SPARE_FILES);
    if open_files < needed {
        return report_failure(&format!(
            "the open-files limit is {open_files}, and {connections} websockets need {needed}"
        ));
    }
    let runtime = match build_runtime() {
        Ok(runtime) => runtime,
        Err(error) => return report_failure(&with_sources(&error)),
    };
    quiet_socket_panics();
    let summary = runtime.block_on(run(connections, open_files));
    print!("{summary}");
    if summary.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Prints every panic as before but a websocket's: its task panics on its first step that fails,
/// as a test does, and when the node fails, thousands of them would print the same lines. The
/// summary counts them by message instead, from the tasks' ends.
fn quiet_socket_panics() {
    let print = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if SOCKET.try_with(|_| {}).is_err() {
            print(info);
        }
    }));
}

/// One run with `connections` websockets: Valkey and the node, the websockets opened and held,
/// the sample, the node's memory, then SIGTERM; what it measured and found. A step of its own that
/// fails panics, once the node and Valkey are gone, as a test's does.
async fn run(connections: usize, open_files: u64) -> Summary {
    eprintln!("load smoke: starting a Valkey container and a node for {connections} websockets");
    let valkey = ValkeyContainer::start().await;
    let events = Valkey::new(&ValkeyUrl::parse(valkey.url()).unwrap())
        .unwrap()
        .event_log();
    let node = Node::start(valkey.url(), connections);
    wait_until_subscribed(&node.url).await;
    let at_rest = resident_kib(node.pid);
    eprintln!(
        "load smoke: opening {connections} websockets at {}",
        node.url
    );
    // Before the tasks start, since the first handshakes run while the last are spawned.
    let started = Instant::now();
    let mut sockets = Sockets::open(&node.url, connections);
    sockets
        .until(started + OPEN_LIMIT, |sockets| {
            sockets.settled() >= connections
        })
        .await;
    let opened = sockets.ready.len();
    let opened_in = started.elapsed();
    let late = connections.saturating_sub(sockets.settled());
    if late > 0 {
        sockets.fail_times(
            format!("while opening: not answered ready within {OPEN_LIMIT:?}"),
            late,
        );
    }
    eprintln!("load smoke: {opened} open; appending an event for a sample of their users");
    sockets.check_sample(&events, connections).await;
    sockets.until(Instant::now() + SETTLE, |_| false).await;
    let memory = Memory {
        at_rest,
        held: resident_kib(node.pid),
    };
    eprintln!("load smoke: sending the node SIGTERM");
    let signalled_at = Instant::now();
    let stopping = tokio::task::spawn_blocking(move || node.binary.terminate(NODE_PATIENCE));
    sockets.close_all(signalled_at).await;
    let output = match stopping.await {
        Ok(output) => Some(output),
        Err(error) => {
            sockets.fail(format!(
                "the node could not be stopped: {}",
                failure_of(error)
            ));
            None
        }
    };
    if let Some(output) = &output
        && output.status.code() != Some(0)
    {
        sockets.fail(format!("the node ended with {}", output.status));
    }
    for failure in [&memory.at_rest, &memory.held]
        .into_iter()
        .filter_map(|read| read.as_ref().err())
    {
        sockets.fail(failure.clone());
    }
    let mut handshakes: Vec<Duration> = sockets.ready.values().copied().collect();
    handshakes.sort_unstable();
    Summary {
        connections,
        open_files,
        node_open_files: node_open_files(output.as_ref()),
        opened,
        opened_in,
        handshakes,
        sampled: sockets.sampled,
        delivered: sockets.delivered.len(),
        slowest_delivery: sockets.delivered.iter().copied().max(),
        memory,
        closes: sockets.closes,
        last_close: sockets.last_close,
        output,
        failures: sockets.failures,
    }
}

/// Waits until the node's subscription to Valkey is up: until then the gateway closes every new
/// socket with 1013 (plan, refinement 3). Once it is up, a socket whose token no user has is
/// refused with `UNAUTHENTICATED` and 4401.
async fn wait_until_subscribed(url: &str) {
    let deadline = Instant::now() + NODE_PATIENCE;
    let mut pause = Duration::from_millis(20);
    loop {
        let mut client = WebSocketClient::connect(url).await;
        client
            .send_json(&json!({ "type": "auth", "token": "a token no user has" }))
            .await;
        match client.next_json_or_close(NODE_PATIENCE).await {
            Received::Json(refusal) => {
                assert_eq!(refusal["data"]["code"], "UNAUTHENTICATED", "{refusal}");
                let close = client.next_close(NODE_PATIENCE).await;
                assert_eq!(close.code, 4401, "{close:?}");
                return;
            }
            Received::Close(close) => {
                assert_eq!(close.code, 1013, "{close:?}");
                assert!(
                    Instant::now() < deadline,
                    "the node's subscription to Valkey was not up within {NODE_PATIENCE:?}"
                );
                sleep(pause).await;
                pause = (pause * 2).min(Duration::from_secs(1));
            }
        }
    }
}

/// The node of a run: this program, started as `node` in a process of its own.
struct Node {
    binary: RunningBinary,
    /// The gateway's `ws://` URL.
    url: String,
    pid: u32,
}

impl Node {
    /// Starts the node on the Valkey at `valkey_url`, with `users` users, once it logs where it
    /// listens. Its environment is empty: it reads none.
    fn start(valkey_url: &str, users: usize) -> Self {
        let program = std::env::current_exe()
            .unwrap_or_else(|error| panic!("cannot find this program to start the node: {error}"));
        let binary = BinaryCommand::new(program)
            .arg("node")
            .arg(valkey_url)
            .arg(users.to_string())
            .spawn();
        let Some(listening) = binary.wait_for_line(is_listening, NODE_PATIENCE) else {
            let output = binary.terminate(NODE_PATIENCE);
            panic!(
                "the node did not log where it listens: {}",
                describe(&output)
            );
        };
        let public = address_in(&listening, "public_addr");
        let pid = serde_json::from_str::<Value>(&listening)
            .ok()
            .and_then(|line| {
                let pid = line["fields"]["pid"].as_u64()?;
                u32::try_from(pid).ok()
            });
        let Some(pid) = pid else {
            panic!("the node did not log its process id: {listening}");
        };
        Self {
            binary,
            url: format!("ws://{public}{PATH}"),
            pid,
        }
    }
}

/// The open-files limit the node logged in its `listening` line.
fn node_open_files(output: Option<&Output>) -> Option<u64> {
    let stdout = String::from_utf8_lossy(&output?.stdout).into_owned();
    stdout.lines().find_map(|line| {
        let line: Value = serde_json::from_str(line).ok()?;
        (line["fields"]["message"] == "listening")
            .then(|| line["fields"]["open_files"].as_u64())
            .flatten()
    })
}

/// The resident memory of process `pid`, in KiB, as `ps` gives it on macOS and on Linux.
fn resident_kib(pid: u32) -> Result<u64, String> {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .map_err(|error| format!("the node's memory could not be read: ps: {error}"))?;
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .map_err(|_| "the node's memory could not be read: ps gave no number".to_owned())
}

/// The node's resident memory, in KiB, or why it could not be read.
struct Memory {
    /// Once it is subscribed, before any websocket opens.
    at_rest: Result<u64, String>,
    /// With every websocket held.
    held: Result<u64, String>,
}

/// What the task of a websocket tells the run.
enum Report {
    /// The websocket was answered `ready`; its handshake took `took`, from its upgrade.
    Ready { index: usize, took: Duration },
    /// A frame came after `ready`: its `id` and its `type`.
    Frame {
        index: usize,
        id: String,
        kind: String,
    },
}

/// What happened to the run's websockets.
enum Happened {
    Report(Report),
    /// The task of a websocket ended: with the node's close, or with the panic of the step that
    /// failed.
    Ended {
        index: usize,
        outcome: Result<Close, String>,
    },
}

/// The life of websocket `index`: it opens once a handshake may start, sends user `index`'s
/// token, and reports `ready`; then it reports every frame that comes, until the node closes it,
/// which it answers. Its first step that fails panics, as a test's does.
async fn socket(
    index: usize,
    url: Arc<str>,
    handshakes: Arc<Semaphore>,
    reports: UnboundedSender<Report>,
) -> Close {
    let handshake = handshakes
        .acquire_owned()
        .await
        .expect("the semaphore of the handshakes is never closed");
    let started = Instant::now();
    let mut client = match timeout(UPGRADE_LIMIT, WebSocketClient::try_connect(&url)).await {
        Ok(Ok(client)) => client,
        Ok(Err(ConnectError::Refused(refusal))) => {
            panic!("the upgrade was answered {}", refusal.status)
        }
        Ok(Err(ConnectError::Failed(error))) => panic!("the upgrade failed: {error}"),
        Err(_) => panic!("the upgrade took more than {UPGRADE_LIMIT:?}"),
    };
    client
        .send_json(&json!({ "type": "auth", "token": token_of(index) }))
        .await;
    match client.next_json_or_close(READY_LIMIT).await {
        Received::Json(frame) if frame["type"] == "ready" => {}
        Received::Json(frame) => panic!("the first frame was {} instead of ready", frame["type"]),
        Received::Close(close) => panic!("closed with {} before ready", close.code),
    }
    let took = started.elapsed();
    drop(handshake);
    // The run stops listening only once every task has ended.
    let _ = reports.send(Report::Ready { index, took });
    loop {
        match client.next_json_or_close(HOLD_LIMIT).await {
            Received::Json(frame) => {
                let text = |field: &str| frame[field].as_str().unwrap_or_default().to_owned();
                let _ = reports.send(Report::Frame {
                    index,
                    id: text("id"),
                    kind: text("type"),
                });
            }
            Received::Close(close) => return close,
        }
    }
}

/// The run's websockets, each held by a task of its own, and what they have told so far.
struct Sockets {
    tasks: JoinSet<Close>,
    /// The websocket of each task.
    indexes: HashMap<Id, usize>,
    reports: UnboundedReceiver<Report>,
    /// The websockets answered `ready`, with how long each handshake took.
    ready: HashMap<usize, Duration>,
    /// The websockets whose task has ended, and how many of them were never `ready`.
    ended: HashSet<usize>,
    ended_unready: usize,
    /// The event each websocket of the sample waits for, and when it was appended.
    awaited: HashMap<usize, (String, Instant)>,
    /// How many events of the sample were appended, and how long each delivered took.
    sampled: usize,
    delivered: Vec<Duration>,
    /// Set once the node was told to stop: a close is then the end the run waits for.
    stopping: Option<Instant>,
    closes: BTreeMap<u16, usize>,
    /// How long after SIGTERM the last websocket ended.
    last_close: Option<Duration>,
    /// What went wrong, and how many times.
    failures: BTreeMap<String, usize>,
}

impl Sockets {
    /// Starts the task of each of `connections` websockets to `url`, at most
    /// [`HANDSHAKES_IN_FLIGHT`] of them in their handshake at once.
    fn open(url: &str, connections: usize) -> Self {
        let url: Arc<str> = Arc::from(url);
        let handshakes = Arc::new(Semaphore::new(HANDSHAKES_IN_FLIGHT));
        let (report, reports) = unbounded_channel();
        let mut tasks = JoinSet::new();
        let mut indexes = HashMap::with_capacity(connections);
        for index in 0..connections {
            let life = socket(index, url.clone(), handshakes.clone(), report.clone());
            let task = tasks.spawn(SOCKET.scope((), life));
            indexes.insert(task.id(), index);
        }
        Self {
            tasks,
            indexes,
            reports,
            ready: HashMap::with_capacity(connections),
            ended: HashSet::new(),
            ended_unready: 0,
            awaited: HashMap::new(),
            sampled: 0,
            delivered: Vec::new(),
            stopping: None,
            closes: BTreeMap::new(),
            last_close: None,
            failures: BTreeMap::new(),
        }
    }

    /// How many websockets are through their handshake: `ready`, or ended before it.
    fn settled(&self) -> usize {
        self.ready.len() + self.ended_unready
    }

    /// Takes in what happens until `done` holds, `deadline` passes, or every task has ended and
    /// told everything; answers whether `done` holds.
    async fn until(&mut self, deadline: Instant, done: impl Fn(&Self) -> bool) -> bool {
        while !done(self) {
            match timeout_at(deadline, self.next()).await {
                Ok(Some(happened)) => self.take_in(happened),
                Ok(None) | Err(_) => break,
            }
        }
        done(self)
    }

    /// The next thing that happens to a websocket, or `None` once every task has ended and told
    /// everything.
    async fn next(&mut self) -> Option<Happened> {
        tokio::select! {
            Some(report) = self.reports.recv() => Some(Happened::Report(report)),
            Some(joined) = self.tasks.join_next_with_id() => {
                let (id, outcome) = match joined {
                    Ok((id, close)) => (id, Ok(close)),
                    Err(error) => (error.id(), Err(failure_of(error))),
                };
                let index = self.indexes.remove(&id).unwrap_or_default();
                Some(Happened::Ended { index, outcome })
            }
            else => None,
        }
    }

    fn take_in(&mut self, happened: Happened) {
        match happened {
            Happened::Report(Report::Ready { index, took }) => {
                self.ready.insert(index, took);
            }
            Happened::Report(Report::Frame { index, id, kind }) => {
                match self.awaited.remove(&index) {
                    Some((awaited, appended)) if awaited == id => {
                        self.delivered.push(appended.elapsed());
                    }
                    _ => self.fail(format!(
                        "a socket got a frame of type {kind:?} that is not its user's event of the \
                         sample"
                    )),
                }
            }
            Happened::Ended { index, outcome } => {
                // A task's reports are all queued before it ends, but the channel and the set are
                // polled apart, so its end can be seen first: what it reported comes first.
                while let Ok(report) = self.reports.try_recv() {
                    self.take_in(Happened::Report(report));
                }
                self.ended(index, outcome);
            }
        }
    }

    /// Takes in the end of websocket `index`: after SIGTERM, a close is what the run waits for;
    /// before, any end is a failure.
    fn ended(&mut self, index: usize, outcome: Result<Close, String>) {
        self.ended.insert(index);
        let ready = self.ready.contains_key(&index);
        if !ready {
            self.ended_unready += 1;
        }
        if let Some(signalled_at) = self.stopping {
            self.last_close = Some(signalled_at.elapsed());
            match outcome {
                Ok(close) => {
                    *self.closes.entry(close.code).or_default() += 1;
                    if close.code != 1001 {
                        self.fail(format!("after SIGTERM: closed with {}", close.code));
                    }
                }
                Err(failure) => self.fail(format!("after SIGTERM: {failure}")),
            }
            return;
        }
        let when = if ready { "while held" } else { "while opening" };
        match outcome {
            Ok(close) => self.fail(format!("{when}: the node closed it with {}", close.code)),
            Err(failure) => self.fail(format!("{when}: {failure}")),
        }
    }

    /// Appends an event of the sample's type for at most [`SAMPLE`] users whose websocket is
    /// held, spread over the ramp, through the Valkey adapter, as a producer does; then waits for
    /// each to reach its user's websocket, within [`SAMPLE_LIMIT`].
    async fn check_sample(&mut self, events: &EventLog, connections: usize) {
        let held: Vec<usize> = (0..connections)
            .filter(|index| self.ready.contains_key(index) && !self.ended.contains(index))
            .collect();
        for index in spread(&held, SAMPLE) {
            let event = UserEvent {
                kind: SAMPLE_TYPE.to_owned(),
                at: OffsetDateTime::now_utc(),
                data: json!({ "sample": index }),
            };
            // Before the append: the event can reach its socket before Valkey's answer comes.
            let appended = Instant::now();
            match events.append(user_of(index), &event).await {
                Ok(id) => {
                    self.awaited.insert(index, (id.to_string(), appended));
                }
                Err(error) => self.fail(format!(
                    "an event of the sample could not be appended: {}",
                    with_sources(&error)
                )),
            }
        }
        self.sampled = self.awaited.len();
        let delivered = self
            .until(Instant::now() + SAMPLE_LIMIT, |sockets| {
                sockets.awaited.is_empty()
            })
            .await;
        if !delivered {
            let missing = self.awaited.len();
            self.fail_times(
                format!("an event of the sample did not reach its socket within {SAMPLE_LIMIT:?}"),
                missing,
            );
        }
    }

    /// Takes in the end of every websocket once the node was sent SIGTERM at `signalled_at`,
    /// within [`CLOSE_LIMIT`]; the tasks still running then are stopped.
    async fn close_all(&mut self, signalled_at: Instant) {
        self.stopping = Some(signalled_at);
        self.until(signalled_at + CLOSE_LIMIT, |_| false).await;
        let left = self.tasks.len();
        if left > 0 {
            self.tasks.shutdown().await;
            self.fail_times(
                format!("after SIGTERM: still open after {CLOSE_LIMIT:?}"),
                left,
            );
        }
    }

    fn fail(&mut self, failure: String) {
        self.fail_times(failure, 1);
    }

    fn fail_times(&mut self, failure: String, times: usize) {
        *self.failures.entry(failure).or_default() += times;
    }
}

/// What the task that ended with `error` said: the message of its panic, as the testkit's client
/// and the task's own steps give it.
fn failure_of(error: JoinError) -> String {
    match error.try_into_panic() {
        Ok(payload) => payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|&text| text.to_owned()))
            .unwrap_or_else(|| "a panic without a message".to_owned()),
        Err(error) => error.to_string(),
    }
}

/// At most `size` of `items`, spread evenly over them.
fn spread(items: &[usize], size: usize) -> Vec<usize> {
    let size = size.min(items.len());
    (0..size).map(|k| items[k * items.len() / size]).collect()
}

/// What a run measured and found.
struct Summary {
    connections: usize,
    open_files: u64,
    node_open_files: Option<u64>,
    opened: usize,
    opened_in: Duration,
    /// How long each handshake took, from its upgrade to `ready`, in order.
    handshakes: Vec<Duration>,
    sampled: usize,
    delivered: usize,
    /// The slowest event of the sample, from its append to its socket.
    slowest_delivery: Option<Duration>,
    memory: Memory,
    closes: BTreeMap<u16, usize>,
    last_close: Option<Duration>,
    /// What the node printed, and how it ended; none when it could not be stopped.
    output: Option<Output>,
    failures: BTreeMap<String, usize>,
}

impl Summary {
    fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    /// The lines the node logged at `WARN` or `ERROR`, at most [`NODE_LINES_SHOWN`], then its
    /// standard error.
    fn node_said(&self) -> Vec<String> {
        let Some(output) = &self.output else {
            return Vec::new();
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let warnings = stdout.lines().filter(|line| {
            serde_json::from_str::<Value>(line)
                .is_ok_and(|line| line["level"] == "WARN" || line["level"] == "ERROR")
        });
        let stderr = String::from_utf8_lossy(&output.stderr);
        warnings
            .take(NODE_LINES_SHOWN)
            .chain(stderr.lines())
            .map(str::to_owned)
            .collect()
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let node_files = self
            .node_open_files
            .map_or_else(|| "unknown".to_owned(), |limit| limit.to_string());
        writeln!(
            f,
            "load smoke: {} websockets on one barras-api node with Valkey",
            self.connections
        )?;
        writeln!(
            f,
            "  open files     {} in the run, {node_files} in the node",
            self.open_files
        )?;
        writeln!(
            f,
            "  opened         {} of {} in {}: upgraded, authenticated and answered ready, at \
             most {HANDSHAKES_IN_FLIGHT} handshakes in flight",
            self.opened,
            self.connections,
            seconds(self.opened_in)
        )?;
        writeln!(
            f,
            "  handshakes     median {}, p99 {}, slowest {}",
            millis(rank(&self.handshakes, 50)),
            millis(rank(&self.handshakes, 99)),
            millis(rank(&self.handshakes, 100))
        )?;
        writeln!(
            f,
            "  sample         {} of {} user events reached their socket, the slowest {} after \
             its append",
            self.delivered,
            self.sampled,
            self.slowest_delivery
                .map_or_else(|| "none".to_owned(), millis)
        )?;
        writeln!(f, "  node memory    {}", self.memory_line())?;
        let closes: Vec<String> = self
            .closes
            .iter()
            .map(|(code, count)| format!("{code} × {count}"))
            .collect();
        writeln!(
            f,
            "  after SIGTERM  closes {}, the last {} after the signal",
            if closes.is_empty() {
                "none".to_owned()
            } else {
                closes.join(", ")
            },
            self.last_close.map_or_else(|| "none".to_owned(), millis)
        )?;
        let status = self.output.as_ref().map_or_else(
            || "not known".to_owned(),
            |output| output.status.to_string(),
        );
        writeln!(f, "  node           ended with {status}")?;
        if self.failures.is_empty() {
            writeln!(f, "  failures       none")?;
            return writeln!(f, "passed");
        }
        for (line, (failure, count)) in self.failures.iter().enumerate() {
            let label = if line == 0 { "failures" } else { "" };
            writeln!(f, "  {label:<15}{count} × {failure}")?;
        }
        writeln!(f, "failed")?;
        let said = self.node_said();
        if !said.is_empty() {
            writeln!(
                f,
                "the node's warnings and errors, then its standard error:"
            )?;
            for line in said {
                writeln!(f, "  {line}")?;
            }
        }
        Ok(())
    }
}

impl Summary {
    fn memory_line(&self) -> String {
        match (&self.memory.at_rest, &self.memory.held) {
            (Ok(at_rest), Ok(held)) => {
                let per_socket = held.saturating_sub(*at_rest) as f64 / self.opened.max(1) as f64;
                format!(
                    "{} at rest, {} with {} websockets held: {per_socket:.1} KiB more a websocket",
                    mib(*at_rest),
                    mib(*held),
                    self.opened
                )
            }
            (Ok(at_rest), Err(_)) => format!("{} at rest, not read with them held", mib(*at_rest)),
            (Err(_), Ok(held)) => format!("not read at rest, {} with them held", mib(*held)),
            (Err(_), Err(_)) => "not read".to_owned(),
        }
    }
}

/// The duration at `per_cent` of `sorted`: 50 for the median, 100 for the slowest.
fn rank(sorted: &[Duration], per_cent: usize) -> Duration {
    let last = sorted.len().saturating_sub(1);
    sorted
        .get((sorted.len() * per_cent / 100).min(last))
        .copied()
        .unwrap_or_default()
}

fn millis(duration: Duration) -> String {
    format!("{} ms", duration.as_millis())
}

fn seconds(duration: Duration) -> String {
    format!("{:.2} s", duration.as_secs_f64())
}

fn mib(kib: u64) -> String {
    format!("{:.1} MiB", kib as f64 / 1024.0)
}
