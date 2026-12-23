//! A Valkey container per test, from the image and the command of the `valkey` service of
//! `compose.yaml`, in plaintext or serving TLS alone.

use std::borrow::Cow;
use std::iter::repeat_with;
use std::process::Command;
use std::time::{Duration, Instant};

use testcontainers::core::{ContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, Image, ImageExt, TestcontainersError};

use crate::authority::ServerCertificate;
use crate::compose::{compose_command, compose_image};
use crate::container::{LABEL, publish_on_loopback, start_at_the_first_free_port, start_failure};
use crate::restart_port;

/// Where Valkey listens inside the container.
const PORT: ContainerPort = ContainerPort::Tcp(6379);

/// What Valkey 9.2 prints on standard output once it accepts connections (BAR-5 plan, appendix
/// A.7), each time it starts.
const READY: &str = "Ready to accept connections tcp";

/// The same, from a server that listens for TLS alone.
const READY_TLS: &str = "Ready to accept connections tls";

/// Where a container that serves TLS finds its certificate and its key. The copy leaves each
/// readable by everyone, so the user `valkey`, which the image's entrypoint switches to, reads
/// the key.
const TLS_DELIVERED: &str = "/tls";

/// How long a container that starts again may take to accept connections; one takes about 0.1
/// second.
const START_LIMIT: Duration = Duration::from_secs(30);

/// How often the start is checked for.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// How many ports a restartable container is tried at. One is nearly always enough: the next is
/// for two tests that pick the same at once, or a program that holds the port.
const PORTS_TRIED: usize = 5;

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
    /// Whether it serves TLS alone, so that `valkey-cli` must speak it too.
    tls: bool,
}

impl ValkeyContainer {
    /// Starts a container from the image of the `valkey` service of `compose.yaml`, with that
    /// service's command, which turns persistence off, and waits until it accepts connections.
    /// Its port is published on `127.0.0.1` only, at a port Docker picks. The test fails when
    /// Docker is not running: a test that skipped itself would hide a failure.
    pub async fn start() -> Self {
        Self::start_with_arguments(&[]).await
    }

    /// [`start`](Self::start), with its port published at a free port of `127.0.0.1` that this
    /// testkit picks, so that [`stop`](Self::stop) and [`start_again`](Self::start_again) keep
    /// it: Docker gives a container a new port each time it starts again, and the client's URL
    /// would then lead nowhere. The port is a [`restart_port`], which nothing is given by itself,
    /// so it stays free while the container is stopped, unless a process asks for that very port.
    pub async fn start_restartable() -> Self {
        Self::start_restartable_at(repeat_with(restart_port).take(PORTS_TRIED)).await
    }

    /// [`start_restartable`](Self::start_restartable), at the first of `ports` that is not taken
    /// when Docker publishes it. The test fails when every one is, and at once on any other
    /// failure.
    pub async fn start_restartable_at(ports: impl IntoIterator<Item = u16>) -> Self {
        start_at_the_first_free_port(ports, async |port| {
            let started = Self::try_start(Server::Plaintext, Some(port), &[]).await;
            if started.is_err() {
                remove_left_behind(port);
            }
            started
        })
        .await
        .unwrap_or_else(|error| panic!("{}", start_failure("a Valkey container", &error)))
    }

    /// [`start`](Self::start), with `arguments` after the service's command, such as
    /// `["--rename-command", "HELLO", ""]`, for a server set up otherwise.
    pub async fn start_with_arguments(arguments: &[&str]) -> Self {
        Self::start_as(Server::Plaintext, arguments).await
    }

    /// [`start`](Self::start), with a server that serves TLS with `certificate`, which a
    /// [`TestAuthority`](crate::TestAuthority) signed, and listens for TLS alone, as a managed
    /// Valkey does: a client that connects in plaintext is cut off. It asks no certificate of
    /// its clients. Its URL is `rediss://`.
    pub async fn start_tls(certificate: &ServerCertificate) -> Self {
        Self::start_as(Server::Tls(certificate), &[]).await
    }

    /// Starts one at a port Docker picks.
    async fn start_as(server: Server<'_>, arguments: &[&str]) -> Self {
        Self::try_start(server, None, arguments)
            .await
            .unwrap_or_else(|error| panic!("{}", start_failure("a Valkey container", &error)))
    }

    async fn try_start(
        server: Server<'_>,
        fixed_port: Option<u16>,
        arguments: &[&str],
    ) -> Result<Self, TestcontainersError> {
        let (name, tag) = compose_image("valkey");
        let mut command = compose_command("valkey");
        command.extend(arguments.iter().map(|&argument| argument.to_owned()));
        let tls = matches!(server, Server::Tls(_));
        if tls {
            // Port 0 turns the plaintext listener off; the TLS one takes its port.
            command.extend([
                "--port".to_owned(),
                "0".to_owned(),
                "--tls-port".to_owned(),
                "6379".to_owned(),
                "--tls-cert-file".to_owned(),
                format!("{TLS_DELIVERED}/server.crt"),
                "--tls-key-file".to_owned(),
                format!("{TLS_DELIVERED}/server.key"),
                "--tls-auth-clients".to_owned(),
                "no".to_owned(),
            ]);
        }
        let image = ThrowawayValkey {
            name,
            tag,
            command,
            ready: if tls { READY_TLS } else { READY },
        };
        let mut request = image
            .with_label(LABEL.0, LABEL.1)
            .with_host_config_modifier(publish_on_loopback(&[(PORT, fixed_port)]));
        if let Server::Tls(certificate) = server {
            request = request
                .with_copy_to(
                    format!("{TLS_DELIVERED}/server.crt"),
                    certificate.certificate_pem().as_bytes().to_vec(),
                )
                .with_copy_to(
                    format!("{TLS_DELIVERED}/server.key"),
                    certificate.key_pem().as_bytes().to_vec(),
                );
        }
        if let Some(port) = fixed_port {
            request = request.with_container_name(name_at(port));
        }
        let container = request.start().await?;
        let port = container
            .get_host_port_ipv4(PORT)
            .await
            .unwrap_or_else(|error| panic!("the container publishes no port for {PORT}: {error}"));
        let scheme = if tls { "rediss" } else { "redis" };
        Ok(Self {
            container,
            url: format!("{scheme}://127.0.0.1:{port}"),
            fixed_port,
            tls,
        })
    }

    /// The URL of the server: `redis://127.0.0.1:<port>`, or `rediss://` from
    /// [`start_tls`](Self::start_tls), with no password, which the server does not ask for.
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
        // Inside the container valkey-cli reads the server, not its certificate, which the tests
        // of the TLS container check with the authority's root.
        let tls: &[&str] = if self.tls {
            &["--tls", "--insecure"]
        } else {
            &[]
        };
        let output = Command::new("docker")
            .args(["exec", self.id(), "valkey-cli"])
            .args(tls)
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
        String::from_utf8_lossy(&output)
            .matches(self.container.image().ready)
            .count()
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

/// The name of this process's container at `port`, by which [`remove_left_behind`] finds it.
fn name_at(port: u16) -> String {
    format!("barras-test-{}-{port}", std::process::id())
}

/// Removes the container that Docker created at `port` and could not start: testcontainers fails
/// before it holds one to remove. When Docker created none there is nothing to remove, and the
/// failure to tell is the start's, so this one's is let go.
fn remove_left_behind(port: u16) {
    let _ = Command::new("docker")
        .args(["rm", "--force", "--volumes", &name_at(port)])
        .output();
}

/// How a container's server listens.
enum Server<'a> {
    Plaintext,
    Tls(&'a ServerCertificate),
}

/// The image of `compose.yaml`, run with the command of its `valkey` service.
#[derive(Debug)]
struct ThrowawayValkey {
    name: String,
    tag: String,
    command: Vec<String>,
    /// The line the server prints once it accepts connections.
    ready: &'static str,
}

impl Image for ThrowawayValkey {
    fn name(&self) -> &str {
        &self.name
    }

    fn tag(&self) -> &str {
        &self.tag
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        vec![WaitFor::message_on_stdout(self.ready)]
    }

    fn cmd(&self) -> impl IntoIterator<Item = impl Into<Cow<'_, str>>> {
        self.command.iter().map(String::as_str)
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[PORT]
    }
}
