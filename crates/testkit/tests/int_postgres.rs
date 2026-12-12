//! The Postgres container of a test, checked through the Docker command line: where it listens,
//! how it runs, and that it goes away with the test; the one that serves TLS alone; and the relay
//! that reaches one through a port of this machine.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Command;

use barras_testkit::{LoopbackRelay, PostgresContainer, TestAuthority};

/// What `docker` printed, trimmed; the test fails when the command does.
fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[tokio::test]
async fn a_container_serves_an_empty_barras_database_on_a_loopback_port() {
    let container = PostgresContainer::start().await;

    let published = docker(&["port", container.id(), "5432/tcp"]);
    let port = published.strip_prefix("127.0.0.1:").unwrap();
    assert_eq!(
        container.url(),
        format!("postgres://barras:barras@127.0.0.1:{port}/barras")
    );
    // Only the loopback address: a container with a known password must not answer the network.
    assert_eq!(published.lines().count(), 1, "{published}");
    assert_eq!(
        docker(&[
            "inspect",
            "--format",
            r#"{{index .Config.Labels "barras-test"}}"#,
            container.id()
        ]),
        "1"
    );
    assert_eq!(container.psql("SHOW fsync"), "off");
    assert_eq!(
        container.psql(
            "SELECT count(*) FROM information_schema.tables \
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema')"
        ),
        "0"
    );
}

#[tokio::test]
async fn a_container_starts_as_the_local_server_unless_it_stands_for_another() {
    let local = PostgresContainer::start().await;
    let elsewhere = PostgresContainer::start_as_another_server().await;

    assert_eq!(local.psql("SHOW cluster_name"), "barras-local");
    assert_eq!(elsewhere.psql("SHOW cluster_name"), "");
    assert_eq!(elsewhere.psql("SHOW fsync"), "off");
}

/// What `psql` inside the container printed on standard error when it connected to its own
/// server over TCP with `settings`, a libpq connection string; nothing when it succeeded.
fn psql_over_tcp_fails_with(container: &PostgresContainer, settings: &str) -> String {
    let output = Command::new("docker")
        .args(["exec", "--env", "PGPASSWORD=barras", container.id(), "psql"])
        .arg(format!(
            "host=127.0.0.1 user=barras dbname=barras {settings}"
        ))
        .args(["--tuples-only", "--no-align", "--command"])
        .arg("SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()")
        .output()
        .unwrap();
    if output.status.success() {
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "t");
        String::new()
    } else {
        String::from_utf8(output.stderr).unwrap()
    }
}

/// The answer of the server at `port` of `127.0.0.1` to the first message of the protocol,
/// which asks for TLS: `S` from a server that serves it, `N` from one that does not.
fn answer_to_tls_request(port: &str) -> [u8; 1] {
    let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    stream
        .write_all(&[0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f])
        .unwrap();
    let mut answer = [0];
    stream.read_exact(&mut answer).unwrap();
    answer
}

#[tokio::test]
async fn a_tls_container_serves_its_certificate_and_refuses_plaintext() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let container = PostgresContainer::start_tls(&authority.server_certificate()).await;

    let published = docker(&["port", container.id(), "5432/tcp"]);
    let port = published.strip_prefix("127.0.0.1:").unwrap();
    assert_eq!(&answer_to_tls_request(port), b"S");
    assert_eq!(container.psql("SHOW ssl"), "on");
    // It stands for a server on another machine, as staging's is.
    assert_eq!(container.psql("SHOW cluster_name"), "");
    assert_eq!(container.psql("SHOW fsync"), "off");
    // The server's certificate chains to the test's authority and names the address.
    let root = format!("{}:/tmp/root.pem", container.id());
    docker(&["cp", authority.root_path().to_str().unwrap(), &root]);
    assert_eq!(
        psql_over_tcp_fails_with(&container, "sslmode=verify-full sslrootcert=/tmp/root.pem"),
        ""
    );
    let refused = psql_over_tcp_fails_with(&container, "sslmode=disable");
    assert!(refused.contains("no encryption"), "{refused}");
}

#[tokio::test]
async fn a_tls_containers_verified_url_names_the_mode_and_the_authoritys_file() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let container = PostgresContainer::start_tls(&authority.server_certificate()).await;

    let url = container.verified_url(&authority);

    let query = url.strip_prefix(container.url()).unwrap();
    let root = query
        .strip_prefix("?sslmode=verify-full&sslrootcert=")
        .unwrap();
    // The folder cargo hands a test is plain enough that its path needs no encoding.
    assert_eq!(root, authority.root_path().to_str().unwrap());
}

#[tokio::test]
async fn a_relay_answers_for_its_target_on_a_loopback_port() {
    let target = PostgresContainer::start_as_another_server().await;
    let relay = LoopbackRelay::start(&target).await;

    let published = docker(&["port", relay.id(), "5432/tcp"]);
    let port = published.strip_prefix("127.0.0.1:").unwrap();
    assert_eq!(
        relay.url(),
        format!("postgres://barras:barras@127.0.0.1:{port}/barras")
    );
    assert_eq!(published.lines().count(), 1, "{published}");
    assert_eq!(
        docker(&[
            "inspect",
            "--format",
            r#"{{index .Config.Labels "barras-test"}}"#,
            relay.id()
        ]),
        "1"
    );
    assert_eq!(&answer_to_tls_request(port), b"N");
}

#[tokio::test]
async fn a_dropped_container_is_removed() {
    let container = PostgresContainer::start().await;
    let id = container.id().to_owned();

    drop(container);

    let left = docker(&[
        "ps",
        "--all",
        "--quiet",
        "--no-trunc",
        "--filter",
        &format!("id={id}"),
    ]);
    assert_eq!(left, "");
}
