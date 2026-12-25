//! The load test of Home (BAR-22 spec §3.17): whether `GET /api/v1/dashboard` holds its budget
//! with 10,000 people in the database, some of whose investments follow quoted cryptos, so that
//! each answer values them at the market (ADR-0049). `just load-dashboard` runs it, by hand and
//! every night on CI, never in `just verify` nor in a pull request's CI:
//!
//! ```text
//! cargo run --release -p barras-api --example load_dashboard
//! ```
//!
//! It starts a Postgres container from the testkit, migrates it and fills it, which takes about
//! 8 GB and most of the run. Then it starts the node: this same program, started again as
//! `load_dashboard node <database url> <keys>`, in a process of its own, as the load smoke's is.
//! The node is the app `build_app` wires, served by `serve` as the binary serves it, with capital on
//! that database and a verifier of the run's tokens; everything else is offline, so it needs no
//! Valkey. Nor is it the binary as deployed: an example builds against the dev-dependencies of
//! `barras-api`, so the node carries their features too, which the release build of `just build`
//! leaves out (ADR-0030).
//!
//! Then it:
//!
//! 1. sends 200 requests a second for a minute, each as another person, whether or not the
//!    earlier ones were answered: a slow node gets no fewer requests for being slow;
//! 2. reads the node's own metrics on its internal port, and holds them to the budget;
//! 3. asks for one of those people and for the largest person there can be, checks that each has
//!    what was written for them, each investment that follows a crypto valued at its market
//!    price, and the activity full, of movements, transactions and transfers for the one and of
//!    transfers alone, its longest items, for the largest; and holds the largest answer, compressed,
//!    to its limit;
//! 4. sends the node SIGTERM, after which it must exit with status 0.
//!
//! It prints each check as it makes it, and exits with status 1 when any failed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // run as a test is: a step that cannot be taken ends the run
#![allow(clippy::print_stdout, clippy::print_stderr)] // a tool run by hand and nightly: what it prints is its report

use std::collections::BTreeMap;
use std::error::Error;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::num::NonZeroU32;
use std::panic;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use barras_adapter_crypto::testing::TestKeys;
use barras_adapter_crypto::{AccessTokenKeys, AccessTokens, HmacKey};
use barras_adapter_http::bind;
use barras_adapter_http::testing::{HttpClient, TestRequest, TestResponse, fetch};
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_redis::{Valkey, ValkeyUrl};
use barras_api::{CapitalPorts, Dependencies, MarketsPorts, NewsPorts, build_app, serve};
use barras_bootstrap::{
    AppEnv, LogLevel, ShutdownSignal, build_runtime, init_logging, install_panic_hook,
    report_failure, report_usage, with_sources,
};
use barras_capital::domain::activity::ACTIVITY_LIMIT;
use barras_identity::ports::AccessTokenIssuer;
use barras_kernel::{Entitlements, Role, SessionId, SystemClock, UserId, bogota_date};
use barras_testkit::process::{BinaryCommand, RunningBinary, address_in, describe, is_listening};
use barras_testkit::{PostgresContainer, closed_port};
use serde_json::Value;
use time::{Date, OffsetDateTime};
use tokio::task::{JoinError, JoinSet};
use tokio::time::{Instant, interval};

const USAGE: &str = "\
usage: load_dashboard                             hold the dashboard to its budget
       load_dashboard node <database url> <keys>  serve the node of a run, which the run starts itself";

/// The route under test.
const DASHBOARD: &str = "/api/v1/dashboard";

/// How many people the database holds, besides the largest one.
const PEOPLE: usize = 10_000;

/// The largest person there can be, past the others.
const LARGEST: usize = PEOPLE + 1;

/// How many days of rates and of snapshots the database holds.
const DAYS: usize = 400;

/// The active accounts of each person.
const ACCOUNTS: usize = 10;

/// The active investments of each person.
const INVESTMENTS: usize = 20;

/// One in so many of a person's investments that are of crypto follows an instrument.
const LINKED_ONE_IN: usize = 2;

/// The movements of each investment.
const MOVEMENTS: usize = 50;

/// The transactions of each account of a person's, so 200 of each person.
const TRANSACTIONS: usize = 20;

/// The transfers each account of a person's sends, so 200 of each person, and as many that reach it.
const TRANSFERS: usize = 20;

/// The most transfers a person may keep (BAR-114 plan R11).
const MOST_TRANSFERS: usize = 100_000;

/// The most active accounts, and the most active investments, a person may have (BAR-22 spec
/// §3.4, §3.5).
const MOST_OF_EACH: usize = 50;

/// How many requests leave in a second.
const REQUESTS_A_SECOND: u32 = 200;

/// How many requests leave: a minute of them.
const REQUESTS: usize = 60 * REQUESTS_A_SECOND as usize;

/// How late the last request may leave. Later than that, this machine could not send at the rate,
/// so the run measured a lighter load than it says.
const SEND_LAG_LIMIT: Duration = Duration::from_secs(1);

/// The budget of the route (docs/standards/performance.md): how many of each hundred answers
/// must start within how long, in seconds, an edge of the node's histogram.
const BUDGET: [(u64, &str); 2] = [(95, "0.08"), (99, "0.2")];

/// The most bytes a compressed answer may take (ADR-0014).
const BODY_LIMIT: usize = 64 * 1024;

/// The connections of the node's pool: `API_DATABASE_POOL_SIZE` of `.env.example`.
const POOL_SIZE: NonZeroU32 = NonZeroU32::new(10).unwrap();

/// Where the node listens: a port of `127.0.0.1` that the system picks.
const LOOPBACK: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// How long the node may take to start, or to exit after SIGTERM: far longer than it takes.
const NODE_PATIENCE: Duration = Duration::from_secs(30);

/// How many lines the node logged at `WARN` or `ERROR` a failed run prints.
const NODE_LINES_SHOWN: usize = 20;

fn main() -> ExitCode {
    // Read lossily, as the binary reads its own: an argument that is not Unicode is just a
    // command line this program does not know.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let runtime = match build_runtime() {
        Ok(runtime) => runtime,
        Err(error) => return report_failure(&with_sources(&error)),
    };
    let outcome = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => runtime.block_on(run()),
        ["node", database_url, keys] => runtime.block_on(serve_node(database_url, keys)),
        _ => return report_usage(&USAGE),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => report_failure(&failure),
    }
}

// The node.

/// What the binary does once configured, on the app the node's dependencies wire: its logs in
/// JSON, one object per line, as any environment but `local` writes them, then the app served on
/// two ports of `127.0.0.1` until SIGTERM.
async fn serve_node(database_url: &str, keys: &str) -> Result<(), String> {
    init_logging(AppEnv::Staging, LogLevel::Info).map_err(whole)?;
    install_panic_hook();
    let url = DatabaseUrl::parse(database_url).map_err(whole)?;
    let pools = Pools::new("barras-api", &url, &url, POOL_SIZE);
    let news = NewsPorts::wire(&pools, Arc::new(SystemClock));
    let markets = MarketsPorts::wire(&pools, Arc::new(SystemClock), &news);
    // No route it asks reads a source, so any key does, and a Valkey that is never there.
    let draft_key = HmacKey::parse(&TestKeys::generate().draft_key).map_err(whole)?;
    let valkey = format!("redis://127.0.0.1:{}", closed_port());
    let valkey = Valkey::new(&ValkeyUrl::parse(&valkey).map_err(whole)?).map_err(whole)?;
    let capital = CapitalPorts::wire(&pools, &valkey, Arc::new(SystemClock), &markets, draft_key);
    let dependencies = Dependencies {
        verifier: Arc::new(tokens_of(keys)?),
        capital: capital.map_err(whole)?,
        markets,
        ..Dependencies::offline().map_err(whole)?
    };
    let app = build_app(dependencies).map_err(whole)?;
    let mut signal = ShutdownSignal::install().map_err(whole)?;
    let public = bind("public", LOOPBACK).await.map_err(whole)?;
    let internal = bind("internal", LOOPBACK).await.map_err(whole)?;
    let public_addr = public.local_addr().map_err(whole)?;
    let internal_addr = internal.local_addr().map_err(whole)?;
    tracing::info!(%public_addr, %internal_addr, "listening");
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

/// The signer and verifier of the run's tokens, on its keys: the run signs, the node verifies.
fn tokens_of(keys: &str) -> Result<AccessTokens, String> {
    Ok(AccessTokens::new(
        AccessTokenKeys::parse(keys).map_err(whole)?,
    ))
}

/// `error` written out whole, its sources included.
fn whole(error: impl Error + 'static) -> String {
    with_sources(&error)
}

// The run.

/// One run, from the empty container to the node's end. A step that cannot be taken panics, once
/// the node and Postgres are gone, as a test's does; a check that fails lets the next ones run.
async fn run() -> Result<(), String> {
    let postgres = PostgresContainer::start().await;
    fill(&postgres).await;
    let keys = TestKeys::generate().access_token_keys;
    let node = Node::start(postgres.url(), &keys);
    // Signed once the database is filled: a token lives for 15 minutes.
    let tokens = tokens_of(&keys)?;
    let mut checks = Checks::default();

    eprintln!("load dashboard: {REQUESTS} requests, {REQUESTS_A_SECOND} a second");
    let load = Load::send(node.public, &tokens).await;
    load.check(&mut checks);
    let metrics = fetch(node.internal, "/metrics").await;
    check_budget(&String::from_utf8_lossy(metrics.bytes()), &mut checks);
    check_people(node.public, &tokens, &mut checks).await;

    let output = node.binary.terminate(NODE_PATIENCE);
    checks.hold(
        output.status.success(),
        format!("the node ended with {}", output.status),
    );
    if checks.failed > 0 {
        print_node_warnings(&output.stdout);
        return Err(format!("{} of the checks failed", checks.failed));
    }
    println!("passed");
    Ok(())
}

/// The checks of a run, each printed as it is made.
#[derive(Default)]
struct Checks {
    failed: usize,
}

impl Checks {
    fn hold(&mut self, held: bool, found: String) {
        println!("  {}  {found}", if held { "ok    " } else { "FAILED" });
        self.failed += usize::from(!held);
    }
}

/// The lines of `stdout` that the node logged at `WARN` or `ERROR`, at most [`NODE_LINES_SHOWN`].
fn print_node_warnings(stdout: &[u8]) {
    let stdout = String::from_utf8_lossy(stdout);
    let warnings = stdout.lines().filter(|line| {
        serde_json::from_str::<Value>(line)
            .is_ok_and(|line| line["level"] == "WARN" || line["level"] == "ERROR")
    });
    for line in warnings.take(NODE_LINES_SHOWN) {
        println!("  the node: {line}");
    }
}

/// The node of a run, in a process of its own.
struct Node {
    binary: RunningBinary,
    public: SocketAddr,
    internal: SocketAddr,
}

impl Node {
    /// Starts the node once it logs where it listens. Its environment is empty: it reads none.
    /// What it is told by its arguments, the URL and the keys, dies with the run.
    fn start(database_url: &str, keys: &str) -> Self {
        let program = std::env::current_exe()
            .unwrap_or_else(|error| panic!("cannot find this program to start the node: {error}"));
        let binary = BinaryCommand::new(program)
            .arg("node")
            .arg(database_url)
            .arg(keys)
            .spawn();
        let Some(listening) = binary.wait_for_line(is_listening, NODE_PATIENCE) else {
            let output = binary.terminate(NODE_PATIENCE);
            panic!(
                "the node did not log where it listens: {}",
                describe(&output)
            );
        };
        Self {
            public: address_in(&listening, "public_addr"),
            internal: address_in(&listening, "internal_addr"),
            binary,
        }
    }
}

// The load.

/// A request for the dashboard of the person `index`, with a token of their own.
fn request(tokens: &AccessTokens, index: usize) -> TestRequest {
    let now = OffsetDateTime::now_utc();
    let token = tokens
        .issue(
            user_of(index),
            SessionId::generate(),
            Role::Trader,
            Entitlements::lite(),
            now,
            now,
        )
        .unwrap()
        .token;
    TestRequest::new("GET", DASHBOARD).header("authorization", &format!("Bearer {token}"))
}

/// The id of person `index`, as [`PERSON`] writes it.
fn user_of(index: usize) -> UserId {
    UserId::parse(&format!("00000000-0000-7000-8000-{index:012x}"))
        .expect("an index below 2^48 makes a UUID")
}

/// What came of the requests of a run.
struct Load {
    /// How many requests ended each way: the status and the error code of an answer, or why
    /// there was none.
    outcomes: BTreeMap<String, usize>,
    /// How long after its time each request was answered whole, in order.
    latencies: Vec<Duration>,
    /// How long after its time the last request left.
    last_lag: Duration,
}

impl Load {
    /// Sends the requests to the node at `node`, each at its time. Each asks for a compressed
    /// answer, as the app does, and each is as another person than those before it, until every
    /// person had one.
    async fn send(node: SocketAddr, tokens: &AccessTokens) -> Self {
        // Signed before the first one leaves, so that signing delays none.
        let requests: Vec<TestRequest> = (0..REQUESTS)
            .map(|sent| request(tokens, 1 + sent % PEOPLE).header("accept-encoding", "gzip"))
            .collect();
        let client = Arc::new(HttpClient::new(node));
        // When the node fails, thousands of tasks would print the same panic: they are counted
        // by message instead, from the tasks' ends.
        let print = panic::take_hook();
        panic::set_hook(Box::new(|_| {}));
        // A tick that comes late is followed at once by those it held up.
        let mut clock = interval(Duration::from_secs(1) / REQUESTS_A_SECOND);
        let mut sending = JoinSet::new();
        let mut last_lag = Duration::ZERO;
        for request in requests {
            let due = clock.tick().await;
            last_lag = due.elapsed();
            let client = Arc::clone(&client);
            sending.spawn(async move { (client.send(request).await, due.elapsed()) });
        }
        let mut outcomes = BTreeMap::new();
        let mut latencies = Vec::with_capacity(REQUESTS);
        while let Some(ended) = sending.join_next().await {
            let outcome = match ended {
                Ok((answer, latency)) => {
                    latencies.push(latency);
                    outcome_of(&answer)
                }
                Err(error) => failure_of(error),
            };
            *outcomes.entry(outcome).or_default() += 1;
        }
        panic::set_hook(print);
        latencies.sort_unstable();
        Self {
            outcomes,
            latencies,
            last_lag,
        }
    }

    fn check(&self, checks: &mut Checks) {
        for (outcome, count) in &self.outcomes {
            checks.hold(outcome == "200", format!("{count} × {outcome}"));
        }
        checks.hold(
            self.last_lag <= SEND_LAG_LIMIT,
            format!("the last request left {:?} after its time", self.last_lag),
        );
        println!(
            "          answered whole, as the client saw it: median {:?}, p95 {:?}, p99 {:?}, \
             slowest {:?}",
            rank(&self.latencies, 50),
            rank(&self.latencies, 95),
            rank(&self.latencies, 99),
            rank(&self.latencies, 100),
        );
    }
}

/// The status of `answer`, and its error code when it has one.
fn outcome_of(answer: &TestResponse) -> String {
    if answer.status == 200 {
        return "200".to_owned();
    }
    let code = answer.error_code().unwrap_or_default();
    format!("{} {code}", answer.status)
}

/// What the task that ended with `error` said: the message of its panic, as the client gives it.
fn failure_of(error: JoinError) -> String {
    match error.try_into_panic() {
        Ok(payload) => payload
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_else(|| "a panic without a message".to_owned()),
        Err(error) => error.to_string(),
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

/// Holds what the node counted, its `metrics`, to the budget. The histogram has no status, so the
/// answers are counted too: a node that refuses everything is fast (BAR-26 plan R5).
fn check_budget(metrics: &str, checks: &mut Checks) {
    let route = format!(r#"method="GET",path="{DASHBOARD}""#);
    let answered = sample(
        metrics,
        &format!(r#"http_requests_total{{{route},status="200"}}"#),
    );
    let timed = sample(
        metrics,
        &format!("http_request_duration_seconds_count{{{route}}}"),
    );
    checks.hold(
        answered == REQUESTS as u64 && timed == answered,
        format!("the node counted {answered} answers with status 200, and timed {timed}"),
    );
    for (per_cent, seconds) in BUDGET {
        let within = sample(
            metrics,
            &format!(r#"http_request_duration_seconds_bucket{{{route},le="{seconds}"}}"#),
        );
        checks.hold(
            timed > 0 && within * 100 >= timed * per_cent,
            format!("{within} of {timed} within {seconds} s, where {per_cent} % must be"),
        );
    }
}

/// The value of `series` in `metrics`, written in Prometheus's text format; 0 when it has none, as
/// the count of something that never happened.
fn sample(metrics: &str, series: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(series)?.trim().parse().ok())
        .unwrap_or(0)
}

/// Checks what the node answers one of the people of the load, and the largest person.
async fn check_people(node: SocketAddr, tokens: &AccessTokens, checks: &mut Checks) {
    let client = HttpClient::new(node);
    // Of the investments 1 to `INVESTMENTS`, every third is of crypto.
    let linked = INVESTMENTS / 3 / LINKED_ONE_IN;
    let every_kind: &[&str] = &["movement", "transaction", "transfer"];
    for (who, index, written, followed, kinds) in [
        ("a person", 1, ACCOUNTS + INVESTMENTS, linked, every_kind),
        (
            "the largest person",
            LARGEST,
            2 * MOST_OF_EACH,
            MOST_OF_EACH,
            &["transfer"],
        ),
    ] {
        let dashboard = client.send(request(tokens, index)).await.json();
        let holdings = dashboard["data"]["holdings"].as_array();
        let holdings = holdings.map_or(&[][..], Vec::as_slice);
        checks.hold(
            holdings.len() == written,
            format!("{who} has {} holdings of {written}", holdings.len()),
        );
        let at_market = |holding: &&Value| holding["valuedBy"] == "market";
        let at_market = holdings.iter().filter(at_market).count();
        checks.hold(
            at_market == followed,
            format!("{who} has {at_market} holdings at their market price of {followed}"),
        );
        let activity = dashboard["data"]["activity"].as_array();
        let activity = activity.map_or(&[][..], Vec::as_slice);
        let of = |item: &str| activity.iter().filter(|done| done["item"] == item).count();
        let counts: Vec<usize> = kinds.iter().map(|kind| of(kind)).collect();
        checks.hold(
            counts.iter().all(|count| *count > 0) && counts.iter().sum::<usize>() == ACTIVITY_LIMIT,
            format!("{who} has {counts:?} of {kinds:?} in the activity, of {ACTIVITY_LIMIT}"),
        );
    }
    let whole = client.send(request(tokens, LARGEST)).await;
    let compressed = client
        .send(request(tokens, LARGEST).header("accept-encoding", "gzip"))
        .await;
    let (whole, compressed_size) = (whole.bytes().len(), compressed.bytes().len());
    checks.hold(
        compressed.header("content-encoding") == Some("gzip") && compressed_size <= BODY_LIMIT,
        format!(
            "the largest answer takes {compressed_size} bytes compressed, of {BODY_LIMIT}, and \
             {whole} as it is"
        ),
    );
}

// The data (BAR-26 plan S8).

/// The id of the person `p` of a statement, as [`user_of`] writes it.
const PERSON: &str = "('00000000-0000-7000-8000-' || lpad(to_hex(p), 12, '0'))::uuid";

/// The listed cryptos a source prices, as the array `ids` of a statement's `listed`.
const LISTED: &str = "(SELECT array_agg(id ORDER BY symbol) AS ids FROM barras.instruments
                       WHERE class = 'crypto' AND source IS NOT NULL AND delisted_at IS NULL) listed";

/// Migrates the database of `postgres` and writes everyone's data. The rows go in by date, not by
/// person, as the jobs and the people write them: the rows of one person lie scattered, which is
/// the slow case.
///
/// It ends once all of it is on the disk. Two of four runs whose load left right behind the last
/// statement missed the budget by one stall of the disk, of about 0.7 s, in the load's first
/// seconds. The minute measures Home, not the end of its own filling.
async fn fill(postgres: &PostgresContainer) {
    let url = DatabaseUrl::parse(postgres.url()).unwrap();
    migrate(&url).await.unwrap();
    let today = bogota_date(OffsetDateTime::now_utc());
    for (what, sql) in [
        ("the market's bars", bars()),
        ("the market's quotes", quotes()),
        ("the people", people()),
        ("their accounts", accounts()),
        ("their transactions", transactions()),
        ("their transfers", transfers()),
        ("their investments", investments()),
        ("their movements", movements()),
        ("what those took from their accounts", opening_balances()),
        ("the rates", rates(today)),
        ("their snapshots", snapshots(today)),
        ("the largest person", largest(today)),
        ("the statistics", "VACUUM ANALYZE".to_owned()),
        // Postgres's own buffers to the system's, then the system's to the disk: the container
        // runs with `fsync` off, so a checkpoint alone leaves them in memory.
        ("a checkpoint", "CHECKPOINT".to_owned()),
        (
            "it all to the disk",
            "COPY (SELECT WHERE false) TO PROGRAM 'sync'".to_owned(),
        ),
    ] {
        let started = Instant::now();
        postgres.psql(&sql);
        eprintln!(
            "load dashboard: wrote {what} in {:.1} s",
            started.elapsed().as_secs_f64()
        );
    }
}

/// The hours of 2 years and the minutes of 30 days of every listed crypto, as many as
/// `barras-ingest` keeps, up to now. They go in by time, as the feed writes them, so that the bars
/// of one instrument lie scattered.
fn bars() -> String {
    format!(
        "INSERT INTO barras.market_bars
             (instrument_id, interval, starts_at, open, high, low, close, volume)
         SELECT id, kept.interval, starts_at, price, price * 1.01, price * 0.99, price * 1.005, 12.5
         FROM (VALUES ('1h', 'hour', interval '2 years'), ('1m', 'minute', interval '30 days'))
                  AS kept (interval, unit, back)
         CROSS JOIN LATERAL generate_series(date_trunc(kept.unit, now() - kept.back), now(),
                                            ('1 ' || kept.unit)::interval) AS starts_at
         CROSS JOIN {LISTED}
         CROSS JOIN LATERAL unnest(listed.ids) WITH ORDINALITY AS instrument (id, n)
         CROSS JOIN LATERAL (
             SELECT (n * 1234.56789012 + extract(day FROM starts_at) * n)::numeric(38, 8) AS price
         ) AS priced
         ORDER BY starts_at"
    )
}

/// The quote of every listed crypto, of the last minute, so in force for as long as the run lasts.
fn quotes() -> String {
    format!(
        "INSERT INTO barras.quotes_latest
             (instrument_id, price, change_24h, high_24h, low_24h, volume_24h, quote_volume_24h, at)
         SELECT id, n * 1240.98765432, 1.23, n * 1300, n * 1200, 1000, 1240000 * n,
                now() - interval '1 second' * n
         FROM {LISTED}
         CROSS JOIN LATERAL unnest(listed.ids) WITH ORDINALITY AS instrument (id, n)"
    )
}

/// Everyone, the largest person included.
fn people() -> String {
    format!(
        "INSERT INTO barras.users (id, email, role, created_at)
         SELECT {PERSON}, 'p' || p || '@load.test', 'trader', now() - interval '{DAYS} days'
         FROM generate_series(1, {LARGEST}) p"
    )
}

/// Each account's opening balance is its balance, since its [`transactions`] add up to 0 and so do
/// its [`transfers`], until [`opening_balances`] adds what its movements took.
fn accounts() -> String {
    format!(
        "INSERT INTO barras.accounts
             (id, user_id, name, kind, institution, currency, balance, opening_balance,
              created_at, updated_at)
         SELECT uuidv7(), {PERSON}, 'Account ' || a,
                (ARRAY['bank', 'exchange', 'cash'])[1 + a % 3],
                (ARRAY['bancolombia', 'binance', NULL])[1 + a % 3],
                (ARRAY['COP', 'USD'])[1 + a % 2],
                1000 + a * 37.25 + p, 1000 + a * 37.25 + p, now() - interval '{DAYS} days', now()
         FROM generate_series(1, {ACCOUNTS}) a, generate_series(1, {PEOPLE}) p"
    )
}

/// Each person's transactions, 2 days apart, the last within the last 2 days, over their accounts
/// in turn. In each ten of an account, an income pays for the nine expenses.
fn transactions() -> String {
    format!(
        "INSERT INTO barras.transactions
             (id, user_id, account_id, kind, amount, category_code, occurred_at, created_at,
              updated_at)
         SELECT uuidv7(), a.user_id, a.id, k.kind,
                CASE k.kind WHEN 'income' THEN 2250.45 ELSE 250.05 END,
                CASE k.kind WHEN 'income' THEN 'salary' ELSE 'groceries' END,
                happened, happened, happened
         FROM barras.accounts a
         CROSS JOIN generate_series(0, {TRANSACTIONS} - 1) t
         CROSS JOIN LATERAL (
             SELECT CASE t % 10 WHEN 0 THEN 'income' ELSE 'expense' END kind,
                    now() - interval '2 days'
                                * ({ACCOUNTS} * ({TRANSACTIONS} - t) - substr(a.name, 9)::int)
                          - interval '1 second' * (hashtext(a.user_id::text) & 131071) happened
         ) k
         ORDER BY happened"
    )
}

/// Each person's transfers, 2 days apart, a day after their transactions, each account in turn
/// sending to the next of its currency: each sends as much as it is sent.
fn transfers() -> String {
    format!(
        "INSERT INTO barras.transfers
             (id, user_id, from_account_id, to_account_id, sent, received, occurred_at, created_at)
         SELECT uuidv7(), a.user_id, a.id, b.id, 125.25, 125.25, happened, happened
         FROM (SELECT id, user_id, substr(name, 9)::int n FROM barras.accounts) a
         JOIN (SELECT id, user_id, substr(name, 9)::int n FROM barras.accounts) b
             ON b.user_id = a.user_id AND b.n = 1 + (a.n + 1) % {ACCOUNTS}
         CROSS JOIN generate_series(0, {TRANSFERS} - 1) t
         CROSS JOIN LATERAL (
             SELECT now() - interval '1 day'
                          - interval '2 days' * ({ACCOUNTS} * ({TRANSFERS} - t) - a.n)
                          - interval '1 second' * (hashtext(a.user_id::text) & 131071) happened
         ) k
         ORDER BY happened"
    )
}

/// A third of each class. With the accounts, which count as bank, each person holds five pairs of
/// class and currency. Half of those of crypto follow a listed one, another for each person.
fn investments() -> String {
    format!(
        "INSERT INTO barras.investments
             (id, user_id, name, class, institution, currency, quantity, last_price, value,
              created_at, updated_at, instrument_id)
         SELECT uuidv7(), {PERSON}, 'Investment ' || i, class,
                CASE class WHEN 'crypto' THEN 'binance' ELSE 'bancolombia' END,
                CASE class WHEN 'crypto' THEN 'USD' ELSE (ARRAY['COP', 'USD'])[1 + i % 2] END,
                CASE class WHEN 'bank' THEN 25000 ELSE 12.5 END,
                CASE class WHEN 'bank' THEN 1 ELSE 450.25 END,
                CASE class WHEN 'bank' THEN 25000 ELSE 5628.13 END,
                now() - interval '{DAYS} days', now(),
                CASE WHEN class = 'crypto' AND i % {LINKED_ONE_IN} = 0
                     THEN listed.ids[1 + (p + i) % cardinality(listed.ids)] END
         FROM {LISTED}, generate_series(1, {INVESTMENTS}) i, generate_series(1, {PEOPLE}) p,
              LATERAL (SELECT (ARRAY['crypto', 'stocks', 'bank'])[1 + i % 3] class) c"
    )
}

/// Each investment's movements, 8 days apart, the last within the last week. Half of those of a
/// crypto or a stock are price updates, which the activity leaves out. Each buy and each deposit took
/// its money from the person's first account of its currency.
fn movements() -> String {
    format!(
        "INSERT INTO barras.investment_movements
             (id, investment_id, user_id, kind, occurred_at, quantity, unit_price, amount, account_id,
              account_amount, created_at)
         SELECT uuidv7(), i.id, i.user_id, k.kind, happened,
                CASE WHEN k.kind = 'buy' THEN 0.25 END,
                CASE WHEN k.kind IN ('buy', 'price_update') THEN 400 + m END,
                CASE WHEN k.kind IN ('deposit', 'interest', 'dividend') THEN 500 END,
                CASE WHEN k.kind IN ('buy', 'deposit') THEN a.id END,
                CASE k.kind WHEN 'buy' THEN round(0.25 * (400 + m), 2) WHEN 'deposit' THEN 500 END,
                happened
         FROM barras.investments i
         JOIN barras.accounts a ON a.user_id = i.user_id
              AND a.name = CASE i.currency WHEN 'USD' THEN 'Account 1' ELSE 'Account 2' END
         CROSS JOIN generate_series(1, {MOVEMENTS}) m
         CROSS JOIN LATERAL (
             SELECT CASE WHEN i.class = 'bank' THEN (ARRAY['deposit', 'interest'])[1 + m % 2]
                         ELSE (ARRAY['buy', 'price_update', 'price_update', 'dividend'])[1 + m % 4]
                    END kind,
                    now() - interval '8 days' * ({MOVEMENTS} - m)
                          - interval '1 second' * (hashtext(i.id::text) & 524287) happened
         ) k
         ORDER BY happened"
    )
}

/// The opening balance of each account that a movement names, which holds what those took.
fn opening_balances() -> String {
    "UPDATE barras.accounts a SET opening_balance = balance + taken.amount
     FROM (SELECT account_id, sum(account_amount) amount FROM barras.investment_movements
           WHERE account_id IS NOT NULL GROUP BY account_id) taken
     WHERE a.id = taken.account_id"
        .to_owned()
}

/// The rate of each currency but the peso for every day from `{DAYS}` days ago to tomorrow, as the
/// jobs leave them.
fn rates(today: Date) -> String {
    format!(
        "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at)
         SELECT currency, date '{today}' - ago, rate - ago * 0.5, source, now()
         FROM generate_series(-1, {DAYS}) ago,
              (VALUES ('USD', 3459.43, 'datos_gov_co'), ('EUR', 3706.39, 'open_er_api'),
                      ('VES', 203.677251, 'open_er_api')) r(currency, rate, source)"
    )
}

/// Everyone's five pairs at the end of each day, up to yesterday's.
fn snapshots(today: Date) -> String {
    format!(
        "INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount)
         SELECT {PERSON}, date '{today}' - ago, class, currency, 100000 + p + ago
         FROM generate_series({DAYS}, 1, -1) ago, generate_series(1, {PEOPLE}) p,
              (VALUES ('crypto', 'USD'), ('stocks', 'COP'), ('stocks', 'USD'),
                      ('bank', 'COP'), ('bank', 'USD')) k(class, currency)"
    )
}

/// The largest person there can be, and the one whose answer compresses worst: as many accounts
/// and investments as a person may have, each named with the 64 characters a name may have,
/// drawn from 42,000 that take four bytes each, with amounts of every digit, as large as four
/// currencies add up to without passing what the figures hold. Every investment follows a crypto,
/// all the listed ones among them, so that Home asks for the most prices one person can. Their
/// transactions, as many as their movements and dated among them, are of a category of their own.
/// They keep as many transfers as a person may, 5 minutes apart, and nothing else of the last day:
/// a transfer is the longest item of the activity, with two names, so it is ten of those. Each buy
/// names an account, in its own currency or in another.
fn largest(today: Date) -> String {
    format!(
        "CREATE FUNCTION pg_temp.a_name() RETURNS text LANGUAGE sql VOLATILE AS $$
             SELECT string_agg(chr(131072 + (random() * 42000)::int), '')
             FROM generate_series(1, 64)
         $$;
         CREATE FUNCTION pg_temp.an_amount() RETURNS numeric LANGUAGE sql VOLATILE AS $$
             SELECT (random() * 1e12)::numeric(20, 2)
         $$;
         INSERT INTO barras.accounts
             (id, user_id, name, kind, institution, currency, balance, created_at, updated_at)
         SELECT uuidv7(), {PERSON}, pg_temp.a_name(), 'exchange', 'scotiabank_colpatria',
                (ARRAY['COP', 'USD', 'EUR', 'VES'])[1 + n % 4], pg_temp.an_amount(), now(), now()
         FROM generate_series(1, {MOST_OF_EACH}) n, (VALUES ({LARGEST})) l(p);
         INSERT INTO barras.investments
             (id, user_id, name, class, institution, currency, quantity, last_price, value,
              created_at, updated_at, instrument_id)
         SELECT uuidv7(), {PERSON}, pg_temp.a_name(), 'crypto', 'scotiabank_colpatria', 'USD',
                (random() * 1e8)::int + random()::numeric + n * 1e-18, value, value, now(), now(),
                listed.ids[1 + n % cardinality(listed.ids)]
         FROM {LISTED}, generate_series(1, {MOST_OF_EACH}) n, (VALUES ({LARGEST})) l(p),
              LATERAL (SELECT pg_temp.an_amount() + 0 * n AS value) v;
         INSERT INTO barras.investment_movements
             (id, investment_id, user_id, kind, occurred_at, quantity, unit_price, account_id,
              account_amount, created_at)
         SELECT uuidv7(), i.id, i.user_id, 'buy',
                now() - interval '1 day' - interval '{DAYS} days' * random(),
                (random() * 1e9)::numeric + 0.123456789012345678,
                (random() * 1e9)::numeric + 0.123456789012345678, a.id, pg_temp.an_amount(), now()
         FROM barras.investments i
         CROSS JOIN generate_series(1, {MOVEMENTS}) m
         JOIN (SELECT id, user_id, row_number() OVER (ORDER BY id) n FROM barras.accounts
               WHERE user_id = (SELECT {PERSON} FROM (VALUES ({LARGEST})) l(p))) a
             ON a.user_id = i.user_id AND a.n = m;
         INSERT INTO barras.transfers
             (id, user_id, from_account_id, to_account_id, sent, received, occurred_at, created_at)
         SELECT uuidv7(), a.user_id, a.id, b.id, pg_temp.an_amount() + 0.01,
                pg_temp.an_amount() + 0.01, now() - interval '5 minutes' * t, now()
         FROM generate_series(1, {MOST_TRANSFERS}) t
         JOIN (SELECT id, user_id, row_number() OVER (ORDER BY id) n FROM barras.accounts
               WHERE user_id = (SELECT {PERSON} FROM (VALUES ({LARGEST})) l(p))) a
             ON a.n = 1 + t % {MOST_OF_EACH}
         JOIN (SELECT id, row_number() OVER (ORDER BY id) n FROM barras.accounts
               WHERE user_id = (SELECT {PERSON} FROM (VALUES ({LARGEST})) l(p))) b
             ON b.n = 1 + (t + 1) % {MOST_OF_EACH};
         INSERT INTO barras.categories (id, user_id, kind, name, created_at, updated_at)
         SELECT uuidv7(), {PERSON}, 'expense', pg_temp.a_name(), now(), now()
         FROM (VALUES ({LARGEST})) l(p);
         INSERT INTO barras.transactions
             (id, user_id, account_id, kind, amount, category_id, occurred_at, created_at,
              updated_at)
         SELECT uuidv7(), a.user_id, a.id, 'expense', pg_temp.an_amount() + 0.01, c.id,
                now() - interval '1 day' - interval '{DAYS} days' * random(), now(), now()
         FROM barras.accounts a JOIN barras.categories c USING (user_id),
              generate_series(1, {MOVEMENTS});
         UPDATE barras.accounts a SET opening_balance = balance - moved.net
         FROM (SELECT account_id, sum(net) net
               FROM (SELECT user_id, account_id, -amount net FROM barras.transactions
                     UNION ALL SELECT user_id, account_id, -account_amount
                     FROM barras.investment_movements WHERE account_id IS NOT NULL
                     UNION ALL SELECT user_id, from_account_id, -sent FROM barras.transfers
                     UNION ALL SELECT user_id, to_account_id, received FROM barras.transfers) one
               WHERE user_id = (SELECT {PERSON} FROM (VALUES ({LARGEST})) l(p))
               GROUP BY account_id) moved
         WHERE a.id = moved.account_id;
         INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount)
         SELECT {PERSON}, date '{today}' - ago, class, currency, pg_temp.an_amount()
         FROM generate_series({DAYS}, 1, -1) ago, (VALUES ({LARGEST})) l(p),
              unnest(ARRAY['crypto', 'stocks', 'bank']) class,
              unnest(ARRAY['COP', 'USD', 'EUR', 'VES']) currency"
    )
}
