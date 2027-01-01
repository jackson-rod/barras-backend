//! `barras-ingest notify <user id> <kind>`, run as the binary against a Postgres container of each
//! test's own and Expo's push service recorded (BAR-31 plan S9): the line it prints for each
//! outcome, its refusal in production before any request, the configuration it reads, the usage
//! it answers a bad argument with, and that no line names a token or the person.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::process::Output;
use std::time::Duration;

use barras_adapter_postgres::{DatabaseUrl, migrate};
use barras_ingest::NotifyConfig;
use barras_testkit::process::{BinaryCommand, describe, text};
use barras_testkit::{PostgresContainer, RecordedSource, closed_port};

const BINARY: &str = env!("CARGO_BIN_EXE_barras-ingest");

/// How long a run may take before the test fails.
const PATIENCE: Duration = Duration::from_secs(30);

/// The recordings of Expo's push service.
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/expo_push");

/// The person of the tests, their address, and the one push token of their live session.
const PERSON: &str = "01900000-0000-7000-8000-000000000001";
const EMAIL: &str = "person@example.com";
const PUSH_TOKEN: &str = "ExponentPushToken[e2e-notify-device]";

/// The access token of Expo's robot user, which the recordings expect.
const ACCESS_TOKEN: &str = "e2e-notify-robot-token";

/// A database of the test's own, with every migration applied and `PERSON` in it.
async fn database() -> PostgresContainer {
    let database = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(database.url()).unwrap())
        .await
        .unwrap();
    database.psql(&format!(
        "INSERT INTO barras.users (id, email, role, created_at) \
         VALUES ('{PERSON}', '{EMAIL}', 'trader', now())"
    ));
    database
}

/// A session of `PERSON`'s that started a minute ago, signed out when `revoked`, with
/// `PUSH_TOKEN`.
fn session_with_the_token(database: &PostgresContainer, revoked: bool) {
    let (revoked_at, revoked_reason) = if revoked {
        ("now()", "'sign_out'")
    } else {
        ("NULL", "NULL")
    };
    database.psql(&format!(
        "INSERT INTO barras.sessions (id, user_id, created_at, last_used_at, revoked_at, \
                                      revoked_reason) \
         VALUES ('01900000-0000-7000-8000-0000000000a1', '{PERSON}', \
                 now() - interval '1 minute', now() - interval '1 minute', {revoked_at}, \
                 {revoked_reason}); \
         INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at) \
         VALUES ('01900000-0000-7000-8000-0000000000a1', '{PERSON}', '{PUSH_TOKEN}', now())"
    ));
}

/// The push service, answering `recording` of the fixtures.
async fn push_service(recording: &str) -> RecordedSource {
    RecordedSource::start(format!("{FIXTURES}/{recording}")).await
}

/// The URL `notify` sends through on `base`.
fn send_url(base: &str) -> String {
    format!("{base}/--/api/v2/push/send")
}

/// A database URL nothing answers at.
fn nowhere() -> String {
    format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    )
}

/// `notify` of `PERSON` and `kind`, in `app_env`, on `database_url` and the service at
/// `push_url`, with `access_token`: every variable it reads, and no other.
fn notify(
    kind: &str,
    app_env: &str,
    database_url: &str,
    push_url: &str,
    access_token: &str,
) -> Output {
    BinaryCommand::new(BINARY)
        .arg("notify")
        .arg(PERSON)
        .arg(kind)
        .env("APP_ENV", app_env)
        .env("INGEST_DATABASE_URL", database_url)
        .env("INGEST_EXPO_PUSH_URL", push_url)
        .env("INGEST_EXPO_ACCESS_TOKEN", access_token)
        .run_within(PATIENCE)
}

/// Fails unless `output` names no token, neither the person nor their address.
fn assert_names_nothing_secret(output: &Output) {
    let printed = format!("{}{}", text(&output.stdout), text(&output.stderr));
    for secret in [ACCESS_TOKEN, PUSH_TOKEN, "e2e-notify-device", PERSON, EMAIL] {
        assert!(!printed.contains(secret), "{secret} printed: {printed}");
    }
}

/// Fails unless `output` is the usage, exit status 2, without reading the environment.
fn assert_usage(output: &Output) {
    assert_eq!(output.status.code(), Some(2), "{}", describe(output));
    assert!(
        text(&output.stderr).starts_with("usage: barras-ingest"),
        "{}",
        describe(output)
    );
    assert_eq!(text(&output.stdout), "");
}

// A runtime of the test's own, which the container and the service must be dropped in.
#[tokio::test]
async fn a_notification_sent_prints_its_counts_and_names_no_token_nor_the_person() {
    let database = database().await;
    session_with_the_token(&database, false);
    let service = push_service("sent.json").await;

    let output = notify(
        "trends",
        "staging",
        database.url(),
        &send_url(&service.url()),
        ACCESS_TOKEN,
    );

    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert_eq!(
        text(&output.stdout),
        "sent: 1 taken, 0 refused, 0 unregistered\n"
    );
    assert_eq!(text(&output.stderr), "");
    assert_names_nothing_secret(&output);
    // A token the service took stays.
    assert_eq!(
        database.psql("SELECT token FROM barras.device_tokens"),
        PUSH_TOKEN
    );
    // Its receipt is read later, by the service's own id.
    assert_eq!(
        database.psql("SELECT id, session_id FROM barras.push_tickets"),
        "0193f6a0-0000-7000-8000-0000000000e2|01900000-0000-7000-8000-0000000000a1"
    );
    // The service is dropped as the test ends: had the notification not been asked for once,
    // with the token's bearer and the Spanish text, the test fails there.
}

#[tokio::test]
async fn a_kind_turned_off_sends_nothing_and_says_so() {
    let database = database().await;
    session_with_the_token(&database, false);
    database.psql(&format!(
        "INSERT INTO barras.notification_preferences (user_id, kind, enabled) \
         VALUES ('{PERSON}', 'trends', false)"
    ));
    let service = push_service("no_exchange.json").await;

    let output = notify(
        "trends",
        "local",
        database.url(),
        &send_url(&service.url()),
        ACCESS_TOKEN,
    );

    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert_eq!(
        text(&output.stdout),
        "nothing sent: the kind is turned off\n"
    );
    assert_eq!(text(&output.stderr), "");
}

#[tokio::test]
async fn a_person_whose_only_token_belongs_to_a_session_ended_is_sent_nothing() {
    let database = database().await;
    session_with_the_token(&database, true);
    let service = push_service("no_exchange.json").await;

    let output = notify(
        "goals",
        "local",
        database.url(),
        &send_url(&service.url()),
        ACCESS_TOKEN,
    );

    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert_eq!(
        text(&output.stdout),
        "nothing sent: no live session has a push token\n"
    );
    assert_eq!(text(&output.stderr), "");
}

#[tokio::test]
async fn production_refuses_the_command_before_any_request() {
    let service = push_service("no_exchange.json").await;

    let output = notify(
        "news",
        "production",
        &nowhere(),
        &send_url(&service.url()),
        ACCESS_TOKEN,
    );

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert_eq!(text(&output.stderr), "notify is refused in production\n");
    assert_eq!(text(&output.stdout), "");
}

#[test]
fn a_database_that_does_not_answer_fails_with_the_use_cases_code() {
    let output = notify(
        "price_alerts",
        "local",
        &nowhere(),
        &send_url(&format!("http://127.0.0.1:{}", closed_port())),
        ACCESS_TOKEN,
    );

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert_eq!(
        text(&output.stderr),
        "the notification was not sent: SETTINGS_UNAVAILABLE\n"
    );
    assert_eq!(text(&output.stdout), "");
    assert!(!text(&output.stderr).contains("secret"));
}

#[test]
fn an_access_token_that_is_not_a_bearer_token_is_refused_naming_no_value() {
    let output = notify(
        "price_alerts",
        "local",
        &nowhere(),
        &send_url(&format!("http://127.0.0.1:{}", closed_port())),
        "a token with spaces",
    );

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert_eq!(
        text(&output.stderr),
        "the access token of the provider `expo_push` is not a bearer token\n"
    );
    assert_eq!(text(&output.stdout), "");
}

#[test]
fn an_empty_environment_names_the_four_variables_of_notify() {
    let output = BinaryCommand::new(BINARY)
        .arg("notify")
        .arg(PERSON)
        .arg("trends")
        .run_within(PATIENCE);

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    let lines: Vec<&str> = text(&output.stderr).lines().collect();
    assert_eq!(lines.len(), NotifyConfig::VARIABLES.len(), "{lines:?}");
    for (line, name) in lines.iter().zip(NotifyConfig::VARIABLES) {
        assert!(
            line.starts_with(&format!("{name} is missing: expected ")),
            "{line}"
        );
    }
    assert_eq!(text(&output.stdout), "");
}

#[test]
fn a_user_id_that_is_not_a_canonical_uuid_is_answered_with_the_usage() {
    for user in ["01900000-0000-7000-8000-00000000000A", "a person"] {
        let output = BinaryCommand::new(BINARY)
            .arg("notify")
            .arg(user)
            .arg("trends")
            .run_within(PATIENCE);

        assert_usage(&output);
    }
}

#[test]
fn a_kind_that_is_not_one_of_the_four_is_answered_with_the_usage() {
    let output = BinaryCommand::new(BINARY)
        .arg("notify")
        .arg(PERSON)
        .arg("weather")
        .run_within(PATIENCE);

    assert_usage(&output);
}

#[test]
fn notify_with_another_count_of_arguments_is_answered_with_the_usage() {
    let output = BinaryCommand::new(BINARY)
        .arg("notify")
        .arg(PERSON)
        .run_within(PATIENCE);

    assert_usage(&output);
}
