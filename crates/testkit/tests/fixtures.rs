//! The fixtures that need no container: a folder of seed files that a test writes, a port of this
//! machine where nothing listens, a certificate authority of the test's own, and a future dropped
//! at one of its waits.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::cell::Cell;
use std::fs;
use std::io;
use std::net::{Ipv4Addr, TcpStream};
use std::path::Path;

use barras_testkit::{SeedFolder, TestAuthority, closed_port, dropped_at_wait};
use tokio::task::yield_now;

const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----";
const PRIVATE_KEY: &str = "-----BEGIN PRIVATE KEY-----";

#[test]
fn a_seed_folder_holds_what_the_test_writes_and_goes_away_with_its_value() {
    let folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), "fixtures-written")
        .with("20261116000001_first.sql", "SELECT 1;")
        .with("20261116000002_bytes.sql", b"SELECT '\xe9';");
    let path = folder.path().to_owned();

    assert_eq!(path.parent(), Some(Path::new(env!("CARGO_TARGET_TMPDIR"))));
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        format!("fixtures-written-{}", std::process::id())
    );
    assert_eq!(
        fs::read_to_string(path.join("20261116000001_first.sql")).unwrap(),
        "SELECT 1;"
    );
    assert_eq!(
        fs::read(path.join("20261116000002_bytes.sql")).unwrap(),
        b"SELECT '\xe9';"
    );

    drop(folder);

    assert!(!path.exists());
}

#[test]
fn a_seed_folder_that_a_killed_run_left_behind_is_emptied_first() {
    let left = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("fixtures-left-{}", std::process::id()));
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("20261116000001_stale.sql"), "SELECT 1;").unwrap();

    let folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), "fixtures-left");

    assert_eq!(folder.path(), left);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[test]
fn nothing_answers_at_a_closed_port() {
    let refused = TcpStream::connect((Ipv4Addr::LOCALHOST, closed_port())).unwrap_err();

    assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused);
}

#[test]
fn an_authority_writes_its_certificate_to_a_file_it_removes_when_dropped() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let path = authority.root_path().to_owned();

    assert!(path.is_absolute(), "{}", path.display());
    assert_eq!(path.parent(), Some(Path::new(env!("CARGO_TARGET_TMPDIR"))));
    assert!(fs::read_to_string(&path).unwrap().starts_with(CERTIFICATE));

    drop(authority);

    assert!(!path.exists(), "{}", path.display());
}

#[test]
fn each_authority_has_a_file_and_a_certificate_of_its_own() {
    let first = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let second = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));

    assert_ne!(first.root_path(), second.root_path());
    assert_ne!(
        fs::read_to_string(first.root_path()).unwrap(),
        fs::read_to_string(second.root_path()).unwrap()
    );
}

#[test]
fn a_server_certificate_comes_with_its_private_key() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));

    for server in [
        authority.server_certificate(),
        authority.server_certificate_for("db.example"),
    ] {
        assert!(server.certificate_pem().starts_with(CERTIFICATE));
        assert!(server.key_pem().starts_with(PRIVATE_KEY));
    }
}

#[tokio::test]
async fn a_future_is_dropped_at_the_wait_asked_for_unless_it_finishes_before() {
    let reached = Cell::new("nothing");
    let waits_twice = async || {
        reached.set("the first wait");
        yield_now().await;
        reached.set("the second wait");
        yield_now().await;
        reached.set("the end");
    };

    for (wait, finishes, reaches) in [
        (1, false, "the first wait"),
        (2, false, "the second wait"),
        (3, true, "the end"),
    ] {
        assert_eq!(dropped_at_wait(wait, waits_twice()).await, finishes);
        assert_eq!(reached.get(), reaches);
    }
}
