//! A Valkey container per test, from the image and the command of the `valkey` service of
//! `compose.yaml`.

use std::borrow::Cow;
use std::process::Command;
use std::time::{Duration, Instant};

use testcontainers::core::{ContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, Image, ImageExt};

use crate::closed_port;
use crate::compose::{compose_command, compose_image};
use crate::container::{LABEL, publish_on_loopback, start_failure};

/// Where Valkey listens inside the container.
const PORT: ContainerPort = ContainerPort::Tcp(6379);

/// What Valkey 9.2 prints on standard output once it accepts connections (BAR-5 plan, appendix
/// A.7), each time it starts.
const READY: &str = "Ready to accept connections tcp";

/// How long a container that starts again may take to accept connections; one takes about 0.1
/// second.
const START_LIMIT: Duration = Duration::from_secs(30);

/// How often the start is checked for.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// A Valkey container that one test started, empty and without persistence. Each test starts
/// its own, so no test sees another's keys or messages, and a container held in a `static` would
/// never be removed: nextest runs every test in a process of its own.
///
/// Dropping it removes the container, also while a failed test unwinds; it must be dropped
/// inside the tokio runtime that started it. A test stopped with SIGTERM or SIGINT, as nextest
/// does at its time limit, removes its containers too. Only SIGKILL leaves one behind, which
/// the label `barras-test=1` finds.
#[derive(Debug)]
pub struct ValkeyContainer {
    container: ContainerAsync<ThrowawayValkey>,
    url: String,
    /// The port of `127.0.0.1` where it was published, by this testkit rather than by Docker,
    /// which gives a container a new port each time it starts again.
    fixed_port: Option<u16>,
}

impl ValkeyContainer {
    /// Starts a container from the image of the `valkey` service of `compose.yaml`, with that
    /// service's command, which turns persistence off, and waits until it accepts connections.
    /// Its port is published on `127.0.0.1` only, at a port Docker picks. The test fails when
    /// Docker is not running: a test that skipped itself would hide a failure.
    pub async fn start() -> Self {
        Self::start_on(None).await
    }

    /// [`start`](Self::start), with its port published at a free port of `127.0.0.1` that this
    /// testkit picks, so that [`stop`](Self::stop) and [`start_again`](Self::start_again) keep
    /// it: Docker gives a container a new port each time it starts again, and the client's URL
    /// would then lead nowhere. Another process could take the port while the container is
    /// stopped, so only the tests that restart Valkey use it.
    pub async fn start_restartable() -> Self {
        Self::start_on(Some(closed_port())).await
    }

    /// [`start`](Self::start), with `arguments` after the service's command, such as
    /// `["--rename-command", "HELLO", ""]`, for a server set up otherwise.
    pub async fn start_with_arguments(arguments: &[&str]) -> Self {
        Self::start_on_with(None, arguments).await
    }

    async fn start_on(fixed_port: Option<u16>) -> Self {
        Self::start_on_with(fixed_port, &[]).await
    }

    async fn start_on_with(fixed_port: Option<u16>, arguments: &[&str]) -> Self {
        let (name, tag) = compose_image("valkey");
        let mut command = compose_command("valkey");
        command.extend(arguments.iter().map(|&argument| argument.to_owned()));
        let container = ThrowawayValkey { name, tag, command }
            .with_label(LABEL.0, LABEL.1)
            .with_host_config_modifier(publish_on_loopback(PORT, fixed_port))
            .start()
            .await
            .unwrap_or_else(|error| panic!("{}", start_failure("a Valkey container", &error)));
        let port = container
            .get_host_port_ipv4(PORT)
            .await
            .unwrap_or_else(|error| panic!("the container publishes no port for {PORT}: {error}"));
        Self {
            container,
            url: format!("redis://127.0.0.1:{port}"),
            fixed_port,
        }
    }

    /// The URL of the server: `redis://127.0.0.1:<port>`, with no password, which the server
    /// does not ask for.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The container's id, for a test that asks Docker about it.
    pub fn id(&self) -> &str {
        self.container.id()
    }

    /// What `valkey-cli`, run inside the container with `args`, prints: its raw output, without
    /// the types it shows on a terminal, trimmed. A test reads and changes the server this way
    /// with no client of its own. The test fails when valkey-cli does.
    pub fn cli(&self, args: &[&str]) -> String {
        let output = Command::new("docker")
            .args(["exec", self.id(), "valkey-cli"])
            .args(args)
            .output()
            .unwrap_or_else(|error| panic!("cannot run valkey-cli in the container: {error}"));
        assert!(
            output.status.success(),
            "valkey-cli {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap_or_else(|error| {
                panic!("valkey-cli {args:?} printed something that is not UTF-8: {error}")
            })
            .trim()
            .to_owned()
    }

    /// Stops Valkey, with SIGTERM, as a deploy or a crash of the server would; the container,
    /// and its port, stay. Only a container of [`start_restartable`](Self::start_restartable)
    /// can stop.
    pub async fn stop(&self) {
        self.require_fixed_port();
        self.container
            .stop()
            .await
            .unwrap_or_else(|error| panic!("cannot stop the Valkey container: {error}"));
    }

    /// Starts Valkey again after [`stop`](Self::stop), on the same port, empty, and waits until
    /// it accepts connections.
    pub async fn start_again(&self) {
        let fixed_port = self.require_fixed_port();
        let started_before = self.starts().await;
        self.container
            .start()
            .await
            .unwrap_or_else(|error| panic!("cannot start the Valkey container again: {error}"));
        let deadline = Instant::now() + START_LIMIT;
        while self.starts().await == started_before {
            assert!(
                Instant::now() < deadline,
                "the Valkey container did not accept connections within {START_LIMIT:?} of \
                 starting again"
            );
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        let port = self
            .container
            .get_host_port_ipv4(PORT)
            .await
            .unwrap_or_else(|error| panic!("the container publishes no port for {PORT}: {error}"));
        assert_eq!(
            port, fixed_port,
            "the Valkey container moved to another port"
        );
    }

    /// Freezes Valkey without closing its connections: they stay open and take what is sent, and
    /// nothing answers, as on a network that drops what comes back.
    pub async fn pause(&self) {
        self.container
            .pause()
            .await
            .unwrap_or_else(|error| panic!("cannot pause the Valkey container: {error}"));
    }

    /// Lets a paused Valkey run again, its connections as they were.
    pub async fn unpause(&self) {
        self.container
            .unpause()
            .await
            .unwrap_or_else(|error| panic!("cannot unpause the Valkey container: {error}"));
    }

    /// How many times Valkey has said it accepts connections: once for each start, since Docker
    /// keeps a container's output across its starts.
    async fn starts(&self) -> usize {
        let output = self
            .container
            .stdout_to_vec()
            .await
            .unwrap_or_else(|error| panic!("cannot read the Valkey container's output: {error}"));
        String::from_utf8_lossy(&output).matches(READY).count()
    }

    fn require_fixed_port(&self) -> u16 {
        self.fixed_port.unwrap_or_else(|| {
            panic!(
                "Docker gives a stopped container a new port when it starts again, so a test that \
                 stops Valkey must start it with ValkeyContainer::start_restartable"
            )
        })
    }
}

/// The image of `compose.yaml`, run with the command of its `valkey` service.
#[derive(Debug)]
struct ThrowawayValkey {
    name: String,
    tag: String,
    command: Vec<String>,
}

impl Image for ThrowawayValkey {
    fn name(&self) -> &str {
        &self.name
    }

    fn tag(&self) -> &str {
        &self.tag
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        vec![WaitFor::message_on_stdout(READY)]
    }

    fn cmd(&self) -> impl IntoIterator<Item = impl Into<Cow<'_, str>>> {
        self.command.iter().map(String::as_str)
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[PORT]
    }
}
