//! The Valkey container of a test, checked through the Docker command line and `valkey-cli`
//! inside it: where it listens, how it runs, that it can stop and start again on the same port,
//! that it can serve TLS alone, and that it goes away with the test.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::net::{Ipv4Addr, TcpListener};
use std::process::Command;

use barras_testkit::{TestAuthority, ValkeyContainer, restart_port};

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
async fn a_container_serves_valkey_on_a_loopback_port_without_persistence() {
    let container = ValkeyContainer::start().await;

    let published = docker(&["port", container.id(), "6379/tcp"]);
    let port = published.strip_prefix("127.0.0.1:").unwrap();
    assert_eq!(container.url(), format!("redis://127.0.0.1:{port}"));
    // Only the loopback address: a server without a password must not answer the network.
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
    assert_eq!(container.cli(&["PING"]), "PONG");
    // No snapshot and no append-only file: its data never outlives it.
    assert_eq!(container.cli(&["CONFIG", "GET", "save"]), "save");
    assert_eq!(
        container.cli(&["CONFIG", "GET", "appendonly"]),
        "appendonly\nno"
    );
}

/// What `valkey-cli`, run inside `container` with `args`, printed on standard output when it
/// succeeded, or on standard error when it failed.
fn valkey_cli(container: &ValkeyContainer, args: &[&str]) -> Result<String, String> {
    let output = Command::new("docker")
        .args(["exec", container.id(), "valkey-cli"])
        .args(args)
        .output()
        .unwrap();
    let printed = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap().trim().to_owned();
    if output.status.success() {
        Ok(printed(output.stdout))
    } else {
        Err(printed(output.stderr))
    }
}

#[tokio::test]
async fn a_tls_container_serves_its_certificate_alone_and_refuses_plaintext() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let container = ValkeyContainer::start_tls(&authority.server_certificate()).await;

    let published = docker(&["port", container.id(), "6379/tcp"]);
    assert_eq!(container.url(), format!("rediss://{published}"));
    assert_eq!(published.lines().count(), 1, "{published}");
    assert_eq!(container.cli(&["PING"]), "PONG");
    assert_eq!(
        container.cli(&["CONFIG", "GET", "tls-auth-clients"]),
        "tls-auth-clients\nno"
    );
    assert_eq!(container.cli(&["CONFIG", "GET", "save"]), "save");
    // The server's certificate chains to the test's authority and names the address.
    let root = format!("{}:/tmp/root.pem", container.id());
    docker(&["cp", authority.root_path().to_str().unwrap(), &root]);
    assert_eq!(
        valkey_cli(&container, &["--tls", "--cacert", "/tmp/root.pem", "PING"]),
        Ok("PONG".to_owned())
    );
    assert!(valkey_cli(&container, &["PING"]).is_err());
}

#[tokio::test]
async fn a_restartable_container_keeps_its_port_across_a_stop_and_a_start() {
    let container = ValkeyContainer::start_restartable().await;
    let url = container.url().to_owned();
    container.cli(&["SET", "barras:test", "kept?"]);

    container.stop().await;

    assert_eq!(
        docker(&["inspect", "--format", "{{.State.Running}}", container.id()]),
        "false"
    );

    container.start_again().await;

    assert_eq!(container.url(), url);
    let published = docker(&["port", container.id(), "6379/tcp"]);
    assert_eq!(format!("redis://{published}"), url);
    assert_eq!(container.cli(&["PING"]), "PONG");
    // Started again empty, as a server without persistence is.
    assert_eq!(container.cli(&["EXISTS", "barras:test"]), "0");
}

#[tokio::test]
async fn a_restartable_container_whose_port_is_taken_starts_on_the_next_one() {
    let holder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let taken = holder.local_addr().unwrap().port();
    let free = restart_port();

    let container = ValkeyContainer::start_restartable_at([taken, free]).await;

    assert_eq!(container.url(), format!("redis://127.0.0.1:{free}"));
    assert_eq!(container.cli(&["PING"]), "PONG");
    // Docker creates a container before it finds its port taken: the one of the first try is gone.
    let left_behind = format!("name=barras-test-{}-{taken}", std::process::id());
    assert_eq!(
        docker(&["ps", "--all", "--quiet", "--filter", &left_behind]),
        ""
    );
}

#[tokio::test]
#[should_panic(expected = "start it with ValkeyContainer::start_restartable")]
async fn stopping_a_container_whose_port_docker_picked_fails_the_test() {
    let container = ValkeyContainer::start().await;

    container.stop().await;
}

#[tokio::test]
async fn a_dropped_container_is_removed() {
    let container = ValkeyContainer::start().await;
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
