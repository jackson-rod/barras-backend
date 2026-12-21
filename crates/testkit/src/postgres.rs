//! A Postgres container per test, from the image of the `postgres` service of `compose.yaml`, one
//! that serves TLS alone, and the two ways to reach one through a relay: another port of this
//! machine, and the test's own thread.

use std::borrow::Cow;
use std::io::Write;
use std::net::SocketAddr;
use std::process::{Command, Stdio};
use std::thread;

use testcontainers::core::{ContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, Image, ImageExt};

use crate::authority::{ServerCertificate, TestAuthority};
use crate::compose::compose_image;
use crate::container::{LABEL, publish_on_loopback, start_failure};
use crate::same_thread_relay::same_thread_relay;

/// The user, the password and the database of every container: a container is thrown away
/// with its test, so these protect nothing.
const USER: &str = "barras";
const PASSWORD: &str = "barras";
const DATABASE: &str = "barras";

/// Where Postgres listens inside the container, and the relay inside its own.
const PORT: ContainerPort = ContainerPort::Tcp(5432);

/// Docker's default network, named outright: a relay finds its target there by the name of the
/// target's network mode, which an engine may otherwise report as `default`, a name no network
/// answers to.
const NETWORK: &str = "bridge";

/// What Postgres prints once it accepts connections.
const READY: &str = "database system is ready to accept connections";

/// The setting the local database starts with, which `seed` and `reset` of the postgres adapter
/// require of a server before they change anything on it (plan, refinement 15). The adapter
/// holds the name, as `LOCAL_CLUSTER_NAME`, and fails a test when `compose.yaml` names another;
/// the testkit cannot take it from there, since the adapter takes the testkit as a
/// dev-dependency, so the adapter's `int_` tests are what fail when this one differs.
const LOCAL_CLUSTER_SETTING: &str = "cluster_name=barras-local";

/// The relay, in Perl, which the Postgres image carries: it listens on port 5432 and copies the
/// bytes of each connection both ways, in a process per connection, to the address of one of its
/// arguments, each in turn: with one, as `ssh -L` does; with several, as a proxy that takes
/// turns between servers does.
const RELAY: &str = r#"
use IO::Select;
use IO::Socket::INET;
$SIG{CHLD} = "IGNORE";
my $listener = IO::Socket::INET->new(LocalPort => 5432, Listen => 16, ReuseAddr => 1)
    or die "cannot listen: $!";
print STDERR "relay ready\n";
my $turn = 0;
while (1) {
    my $client = $listener->accept or next;
    my $target = $ARGV[$turn++ % @ARGV];
    if (fork) { close $client; next; }
    my $server = IO::Socket::INET->new(PeerAddr => $target) or exit 1;
    my $both = IO::Select->new($client, $server);
    while (1) {
        for my $from ($both->can_read) {
            my $to = $from == $client ? $server : $client;
            my $read = sysread($from, my $bytes, 65536) or exit 0;
            for (my $sent = 0; $sent < $read;) {
                $sent += syswrite($to, $bytes, $read - $sent, $sent) // exit 0;
            }
        }
    }
}
"#;

/// What the relay prints once it listens.
const RELAY_READY: &str = "relay ready";

/// Where a TLS container receives its certificate and key. Docker copies them in owned by root
/// and readable by all, and Postgres refuses a key that is not its own user's and private.
const TLS_DELIVERED: &str = "/tls";

/// The shell that starts a TLS container in place of the image's entrypoint, as root: it copies
/// the certificate and the key where the server's user owns them, private, writes an `hba` file
/// that lets in TCP over TLS alone, and hands over to the image's entrypoint with its arguments.
/// It runs before that entrypoint, since the server it starts first to create the database takes
/// the same settings. The `local` line lets that server in through its socket, as the image's own
/// file does.
const TLS_SETUP: &str = r#"set -e
install -d -o postgres -g postgres -m 0700 /run/barras-tls
install -o postgres -g postgres -m 0600 /tls/server.crt /tls/server.key /run/barras-tls/
printf 'local all all trust\nhostssl all all all scram-sha-256\n' > /run/barras-tls/pg_hba.conf
exec docker-entrypoint.sh "$@"
"#;

/// The settings of a TLS server: the files [`TLS_SETUP`] writes.
const TLS_SETTINGS: [&str; 8] = [
    "-c",
    "ssl=on",
    "-c",
    "ssl_cert_file=/run/barras-tls/server.crt",
    "-c",
    "ssl_key_file=/run/barras-tls/server.key",
    "-c",
    "hba_file=/run/barras-tls/pg_hba.conf",
];

/// A Postgres 18 container that one test started, with an empty database `barras`. Each test
/// starts its own, so no test sees another's data, and a container held in a `static` would
/// never be removed: nextest runs every test in a process of its own.
///
/// Dropping it removes the container, also while a failed test unwinds; it must be dropped
/// inside the tokio runtime that started it. A test stopped with SIGTERM or SIGINT, as nextest
/// does at its time limit, removes its containers too. Only SIGKILL leaves one behind, which
/// the label `barras-test=1` finds.
#[derive(Debug)]
pub struct PostgresContainer {
    container: ContainerAsync<ThrowawayPostgres>,
    url: String,
}

impl PostgresContainer {
    /// Starts a container from the image of the `postgres` service of `compose.yaml`, with `fsync`
    /// off, since its data never outlives it, and the `cluster_name` of the local database, by
    /// which `seed` and `reset` know its server for the local one. Waits until it accepts
    /// connections. Its port is published on `127.0.0.1` only, at a port Docker picks. The test
    /// fails when Docker is not running: a test that skipped itself would hide a failure.
    pub async fn start() -> Self {
        Self::start_with(Server::Local).await
    }

    /// [`start`](Self::start), without the `cluster_name` of the local database: a server that
    /// stands for one on another machine, such as staging, which `seed` and `reset` must refuse
    /// through whatever port of this machine reaches it.
    pub async fn start_as_another_server() -> Self {
        Self::start_with(Server::Another).await
    }

    /// [`start_as_another_server`](Self::start_as_another_server), with a server that serves TLS
    /// with `certificate`, which a [`TestAuthority`] signed, and lets in TCP over TLS alone, as a
    /// managed database does: a client that connects in plaintext is refused, by the server's
    /// `hba` rules, before it authenticates.
    pub async fn start_tls(certificate: &ServerCertificate) -> Self {
        Self::start_with(Server::Tls(certificate)).await
    }

    async fn start_with(server: Server<'_>) -> Self {
        let (name, tag) = compose_image("postgres");
        let image = ThrowawayPostgres {
            name,
            tag,
            local: matches!(server, Server::Local),
            tls: matches!(server, Server::Tls(_)),
        };
        let mut request = image
            .with_label(LABEL.0, LABEL.1)
            .with_network(NETWORK)
            .with_host_config_modifier(publish_on_loopback(&[(PORT, None)]));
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
        let container = request
            .start()
            .await
            .unwrap_or_else(|error| panic!("{}", start_failure("a Postgres container", &error)));
        let url = database_url(published_port(&container).await);
        Self { container, url }
    }

    /// The URL of the database, with its credentials:
    /// `postgres://barras:barras@127.0.0.1:<port>/barras`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// [`url`](Self::url), with the query that has a client verify the server against
    /// `authority`, the one that signed the certificate of a [`start_tls`](Self::start_tls)
    /// container: `?sslmode=verify-full&sslrootcert=<the authority's file>`, the path
    /// percent-encoded.
    pub fn verified_url(&self, authority: &TestAuthority) -> String {
        let root = authority
            .root_path()
            .to_str()
            .unwrap_or_else(|| panic!("the authority's file has a path that is not UTF-8"));
        format!(
            "{}?sslmode=verify-full&sslrootcert={}",
            self.url,
            percent_encoded(root)
        )
    }

    /// [`url`](Self::url), through a relay on the test's own thread, for a test that counts the
    /// waits of a call, as with [`dropped_at_wait`](crate::dropped_at_wait). Straight to the
    /// container, an answer can be there before the driver reads it, and a round trip then has
    /// no wait: on a machine short of CPU, often. Through the relay each round trip waits at least
    /// once; how many times more still varies.
    ///
    /// The relay lives as long as the runtime, which must be of one thread, as `#[tokio::test]`
    /// builds it: any other fails the test.
    pub async fn same_thread_url(&self) -> String {
        database_url(same_thread_relay(published_port(&self.container).await).await)
    }

    /// The container's id, for a test that asks Docker about it.
    pub fn id(&self) -> &str {
        self.container.id()
    }

    /// What `psql`, run inside the container as its user on the database `barras`, prints for
    /// `sql`: its rows, one per line, without headers or alignment, trimmed. A test reads and
    /// changes the database this way without a driver of its own, which only the postgres adapter
    /// and the testkit may take. The test fails when psql does.
    pub fn psql(&self, sql: &str) -> String {
        let output = Command::new("docker")
            .args(["exec", self.id(), "psql"])
            .args([format!("--username={USER}"), format!("--dbname={DATABASE}")])
            .args(["--quiet", "--tuples-only", "--no-align", "--command", sql])
            .output()
            .unwrap_or_else(|error| panic!("cannot run psql in the container: {error}"));
        assert!(
            output.status.success(),
            "psql {sql}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap_or_else(|error| {
                panic!("psql {sql} printed something that is not UTF-8: {error}")
            })
            .trim()
            .to_owned()
    }

    /// What `psql`, run inside the container as its user on the database `barras`, prints for
    /// `script`, which it reads on its standard input, as the roles task of `infra/staging` hands
    /// it `roles.sql`: its rows, without headers or alignment, trimmed. Each of `env` reaches
    /// psql's environment by its name alone, its value never on a command line, as the task's
    /// passwords reach it: `\getenv` reads them there, and `--command` runs no `\getenv`. psql
    /// stops at the first error, and the test fails when it does.
    pub fn psql_script(&self, script: &str, env: &[(&str, &str)]) -> String {
        let mut command = Command::new("docker");
        command.args(["exec", "--interactive"]);
        for &(name, value) in env {
            // `--env NAME` without a value takes it from the environment of docker's client.
            command.env(name, value).args(["--env", name]);
        }
        let mut psql = command
            .args([self.id(), "psql"])
            .args([format!("--username={USER}"), format!("--dbname={DATABASE}")])
            .args(["--no-psqlrc", "--quiet", "--tuples-only", "--no-align"])
            .args(["--set", "ON_ERROR_STOP=on"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("cannot run psql in the container: {error}"));
        let mut input = psql
            .stdin
            .take()
            .unwrap_or_else(|| panic!("psql has no standard input"));
        // Written from a thread of its own, so that psql's output, read meanwhile, never fills
        // its pipe and leaves both waiting; dropped at the end, which psql reads as the end.
        let script = script.to_owned();
        let writer = thread::spawn(move || input.write_all(script.as_bytes()));
        let output = psql
            .wait_with_output()
            .unwrap_or_else(|error| panic!("psql did not end: {error}"));
        writer
            .join()
            .unwrap_or_else(|_| panic!("the script's writer panicked"))
            .unwrap_or_else(|error| panic!("cannot hand psql the script: {error}"));
        assert!(
            output.status.success(),
            "psql of a script: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap_or_else(|error| panic!("psql printed something that is not UTF-8: {error}"))
            .trim()
            .to_owned()
    }
}

/// A relay from a port of `127.0.0.1` to the Postgres of a [`PostgresContainer`], in a container
/// of its own: what `ssh -L`, `kubectl port-forward` or a cloud SQL proxy makes of a port of this
/// machine, the first hop to a server on another one. Its address passes the local-database
/// guard, whatever server is behind it.
///
/// Dropping it removes its container, as for a [`PostgresContainer`], whose label it carries.
#[derive(Debug)]
pub struct LoopbackRelay {
    container: ContainerAsync<Relay>,
    url: String,
}

impl LoopbackRelay {
    /// Starts a relay to the Postgres of `target`, which it reaches on Docker's bridge network,
    /// and waits until it listens. It runs on the image of `compose.yaml`, so it needs no image of
    /// its own.
    pub async fn start(target: &PostgresContainer) -> Self {
        Self::start_to(&[target]).await
    }

    /// [`start`](Self::start), with a relay that sends each new connection to `first` and
    /// `second` in turn, `first` first: one port of this machine that leads to another server on
    /// each connection, as a proxy that takes turns between two does. What the first connection
    /// learnt of its server says nothing of the server of the next.
    pub async fn start_alternating(first: &PostgresContainer, second: &PostgresContainer) -> Self {
        Self::start_to(&[first, second]).await
    }

    async fn start_to(targets: &[&PostgresContainer]) -> Self {
        let mut addresses = Vec::new();
        for target in targets {
            let address = target
                .container
                .get_bridge_ip_address()
                .await
                .unwrap_or_else(|error| {
                    panic!("the target container has no bridge address: {error}")
                });
            addresses.push(SocketAddr::new(address, PORT.as_u16()).to_string());
        }
        let (name, tag) = compose_image("postgres");
        let container = Relay {
            name,
            tag,
            targets: addresses,
        }
        .with_label(LABEL.0, LABEL.1)
        .with_network(NETWORK)
        .with_host_config_modifier(publish_on_loopback(&[(PORT, None)]))
        .start()
        .await
        .unwrap_or_else(|error| panic!("{}", start_failure("a relay container", &error)));
        let url = database_url(published_port(&container).await);
        Self { container, url }
    }

    /// The URL of the target's database through the relay, with its credentials:
    /// `postgres://barras:barras@127.0.0.1:<port>/barras`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The container's id, for a test that asks Docker about it.
    pub fn id(&self) -> &str {
        self.container.id()
    }
}

/// The port of `127.0.0.1` where `container` publishes [`PORT`].
async fn published_port<I: Image>(container: &ContainerAsync<I>) -> u16 {
    container
        .get_host_port_ipv4(PORT)
        .await
        .unwrap_or_else(|error| panic!("the container publishes no port for {PORT}: {error}"))
}

/// The URL of the database `barras` at `port` of `127.0.0.1`.
fn database_url(port: u16) -> String {
    format!("postgres://{USER}:{PASSWORD}@127.0.0.1:{port}/{DATABASE}")
}

/// `text` as a URL's query value: every byte but the unreserved ones and `/` percent-encoded.
fn percent_encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// The server a [`PostgresContainer`] stands for.
enum Server<'a> {
    /// The local database, with its `cluster_name`.
    Local,
    /// A server on another machine, without it.
    Another,
    /// A server on another machine that serves TLS with this certificate, and refuses plaintext.
    Tls(&'a ServerCertificate),
}

/// The image of `compose.yaml`, run as a throwaway database.
#[derive(Debug)]
struct ThrowawayPostgres {
    name: String,
    tag: String,
    /// Whether its server starts as the local one, with the `cluster_name` of the local database.
    local: bool,
    /// Whether its server serves TLS alone, with the certificate copied to [`TLS_DELIVERED`].
    tls: bool,
}

impl Image for ThrowawayPostgres {
    fn name(&self) -> &str {
        &self.name
    }

    fn tag(&self) -> &str {
        &self.tag
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        // The image first runs a temporary server to create the database, which prints the line
        // on standard output, then starts the server that stays, which prints it on standard
        // error. Only that second one accepts connections over TCP.
        vec![
            WaitFor::message_on_stderr(READY),
            WaitFor::message_on_stdout(READY),
        ]
    }

    fn env_vars(
        &self,
    ) -> impl IntoIterator<Item = (impl Into<Cow<'_, str>>, impl Into<Cow<'_, str>>)> {
        [
            ("POSTGRES_USER", USER),
            ("POSTGRES_PASSWORD", PASSWORD),
            ("POSTGRES_DB", DATABASE),
        ]
    }

    fn entrypoint(&self) -> Option<&str> {
        self.tls.then_some("sh")
    }

    fn cmd(&self) -> impl IntoIterator<Item = impl Into<Cow<'_, str>>> {
        // `sh -c` takes the word after the script as its `$0`, and the rest as `"$@"`.
        let mut command = if self.tls {
            vec!["-c", TLS_SETUP, "sh"]
        } else {
            Vec::new()
        };
        command.extend(["postgres", "-c", "fsync=off"]);
        if self.local {
            command.extend(["-c", LOCAL_CLUSTER_SETTING]);
        }
        if self.tls {
            command.extend(TLS_SETTINGS);
        }
        command
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[PORT]
    }
}

/// The image of `compose.yaml`, run as a relay to `targets` instead of as a database.
#[derive(Debug)]
struct Relay {
    name: String,
    tag: String,
    /// The address and port of each Postgres it relays to, in the order it takes them.
    targets: Vec<String>,
}

impl Image for Relay {
    fn name(&self) -> &str {
        &self.name
    }

    fn tag(&self) -> &str {
        &self.tag
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        vec![WaitFor::message_on_stderr(RELAY_READY)]
    }

    fn entrypoint(&self) -> Option<&str> {
        Some("perl")
    }

    fn cmd(&self) -> impl IntoIterator<Item = impl Into<Cow<'_, str>>> {
        let mut command = vec!["-e", RELAY];
        command.extend(self.targets.iter().map(String::as_str));
        command
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[PORT]
    }
}
