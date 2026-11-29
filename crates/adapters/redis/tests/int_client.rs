//! The client against a real Valkey, in a container of each test's own: built without
//! connecting, its readiness check up and down with a fixed sentence, a password that reaches the
//! server and shows in no error, and a command during an outage that gives up within its second.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::time::{Duration, Instant};

use barras_adapter_redis::{Valkey, ValkeyUnavailable, ValkeyUrl};
use barras_testkit::{ValkeyContainer, closed_port};

/// What a test keeps secret; no error may show it.
const PASSWORD: &str = "hunter2-secret";

/// Every command gives up after this long (plan, refinement 1); a test allows the margin a busy
/// machine needs on top.
const LIMIT: Duration = Duration::from_secs(1);
const MARGIN: Duration = Duration::from_millis(500);

fn client(url: &str) -> Valkey {
    Valkey::new(&ValkeyUrl::parse(url).unwrap()).unwrap()
}

#[tokio::test]
async fn the_check_passes_against_a_valkey_that_answers() {
    let container = ValkeyContainer::start().await;
    let valkey = client(container.url());

    assert_eq!(valkey.check().await, Ok(()));
}

/// The connections of redis-rs that Valkey holds: the client names itself to the server.
fn clients_of_the_adapter(container: &ValkeyContainer) -> usize {
    container
        .cli(&["CLIENT", "LIST"])
        .lines()
        .filter(|line| line.contains("lib-name=redis-rs"))
        .count()
}

#[tokio::test]
async fn a_client_connects_to_nothing_until_a_command_needs_it() {
    let container = ValkeyContainer::start().await;

    let valkey = client(container.url());
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert_eq!(clients_of_the_adapter(&container), 0);
    valkey.check().await.unwrap();
    assert_eq!(clients_of_the_adapter(&container), 1);
}

#[tokio::test]
async fn the_check_against_a_closed_port_fails_once_its_second_has_passed() {
    // The client retries a refused connection until the command's limit.
    let valkey = client(&format!("redis://127.0.0.1:{}", closed_port()));
    let started = Instant::now();

    let checked = valkey.check().await;

    let elapsed = started.elapsed();
    assert_eq!(checked, Err(ValkeyUnavailable::NoAnswerInTime));
    assert_eq!(
        checked.unwrap_err().to_string(),
        "no answer within 1 second"
    );
    assert!(elapsed >= LIMIT && elapsed < LIMIT + MARGIN, "{elapsed:?}");
}

#[tokio::test]
async fn a_command_during_an_outage_gives_up_within_its_second_and_works_once_valkey_is_back() {
    let container = ValkeyContainer::start_restartable().await;
    let valkey = client(container.url());
    valkey.check().await.unwrap();

    container.stop().await;
    let started = Instant::now();
    let checked = valkey.check().await;
    let elapsed = started.elapsed();

    let error = checked.unwrap_err();
    assert!(
        matches!(
            error,
            ValkeyUnavailable::NoAnswerInTime
                | ValkeyUnavailable::ConnectionRefused
                | ValkeyUnavailable::ConnectionFailed
        ),
        "{error:?}"
    );
    assert!(elapsed < LIMIT + MARGIN, "{elapsed:?}");

    container.start_again().await;
    // The client reconnects on its own, so a check soon passes again.
    let deadline = Instant::now() + Duration::from_secs(10);
    while valkey.check().await.is_err() {
        assert!(Instant::now() < deadline, "the client never reconnected");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_password_in_the_url_reaches_the_server_and_no_error_shows_it() {
    let container = ValkeyContainer::start().await;
    container.cli(&["CONFIG", "SET", "requirepass", PASSWORD]);
    let port = container.url().rsplit(':').next().unwrap().to_owned();
    let right = client(&format!("redis://:{PASSWORD}@127.0.0.1:{port}"));
    let wrong = client(&format!("redis://:wrong-{PASSWORD}@127.0.0.1:{port}"));
    let none = client(container.url());

    assert_eq!(right.check().await, Ok(()));
    // The client retries a refused connection without end, so the check gives up at its second.
    for refused in [wrong.check().await, none.check().await] {
        let error = refused.unwrap_err();
        assert_eq!(error, ValkeyUnavailable::NoAnswerInTime);
        for shown in [error.to_string(), format!("{error:?}")] {
            assert!(!shown.contains(PASSWORD), "{shown}");
        }
    }
}

#[tokio::test]
async fn a_client_refused_for_longer_than_redis_rs_s_retries_recovers_once_its_password_is_accepted()
 {
    let container = ValkeyContainer::start().await;
    container.cli(&["CONFIG", "SET", "requirepass", PASSWORD]);
    let port = container.url().rsplit(':').next().unwrap().to_owned();
    let late = format!("late-{PASSWORD}");
    let valkey = client(&format!("redis://:{late}@127.0.0.1:{port}"));

    // redis-rs gives up after six retries, 6 to 13 seconds, and keeps a failure that is not one
    // of input and output for good (plan, appendix A.1): as when the user is created after the
    // node starts.
    let refused_until = Instant::now() + Duration::from_secs(14);
    while Instant::now() < refused_until {
        assert_eq!(valkey.check().await, Err(ValkeyUnavailable::NoAnswerInTime));
    }
    container.cli(&[
        "-a",
        PASSWORD,
        "--no-auth-warning",
        "CONFIG",
        "SET",
        "requirepass",
        &late,
    ]);

    let deadline = Instant::now() + Duration::from_secs(5);
    while valkey.check().await.is_err() {
        assert!(Instant::now() < deadline, "the client never recovered");
    }
}
