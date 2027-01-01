//! The job that reads what became of the notifications, run in process against a Postgres container
//! of each test's own, a clock the test sets and Expo's push service recorded (BAR-57 plan R11):
//! what one run deletes, forgets and logs, and its code when Expo refuses the access token. Which
//! receipts are asked for and when is the use case's tests', and each statement the repositories'.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_jobs::{Job, JobError};
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_providers::{
    ClientSettings, ExpoPushSender, ProviderMetrics, SourceUrl, UserAgent,
};
use barras_ingest::Dependencies;
use barras_ingest::push_receipts::ReadReceipts;
use barras_kernel::FixedClock;
use barras_testkit::{PostgresContainer, RecordedSource};
use serde_json::{Value, json};
use time::macros::datetime;
use tokio_util::sync::CancellationToken;

use crate::support::logged;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/expo_push");
const ACCESS_TOKEN: &str = "e2e-receipts-robot-token";
const PERSON: &str = "01900000-0000-7000-8000-000000000001";

/// Three phones of `PERSON`, each sent a notification 20 minutes before the run.
async fn database() -> (PostgresContainer, Pools) {
    let database = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(database.url()).unwrap();
    migrate(&url).await.unwrap();
    database.psql(&format!(
        "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ('{PERSON}', 'person@example.com', 'trader', now()); \
         INSERT INTO barras.sessions (id, user_id, created_at, last_used_at) \
             SELECT ('01900000-0000-7000-8000-0000000000a' || n)::uuid, '{PERSON}', now(), now() \
             FROM generate_series(1, 3) AS n; \
         INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at) \
             SELECT id, '{PERSON}', 'ExponentPushToken[e2e-' || right(id::text, 1) || ']', \
                    TIMESTAMPTZ '2027-01-01 11:00:00Z' \
             FROM barras.sessions; \
         INSERT INTO barras.push_tickets (id, session_id, sent_at) \
             SELECT '0193f6a0-0000-7000-8000-00000000000' || right(id::text, 1), id, \
                    TIMESTAMPTZ '2027-01-01 11:40:00Z' \
             FROM barras.sessions"
    ));
    let pools = Pools::new("e2e_push_receipts", &url, &url, NonZeroU32::new(2).unwrap());
    (database, pools)
}

/// One run of the job at noon, on the service that answers `recording`, and the lines it logs.
async fn run(pools: &Pools, recording: &str) -> (Result<(), JobError>, Vec<Value>) {
    let service = RecordedSource::start(format!("{FIXTURES}/{recording}")).await;
    let url = format!("{}/--/api/v2/push/send", service.url());
    let metrics = Dependencies::new(pools.clone()).unwrap().metrics;
    let expo = ExpoPushSender::new(
        &SourceUrl::parse(&url).unwrap(),
        ACCESS_TOKEN.to_owned(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        ClientSettings::default(),
        &ProviderMetrics::register(metrics.registry()).unwrap(),
    )
    .unwrap();
    let clock = Arc::new(FixedClock::new(datetime!(2027-01-01 12:00 UTC)));
    let job = ReadReceipts::new(pools, Arc::new(expo), clock);
    logged(job.run(CancellationToken::new())).await
}

fn assert_says_nobody(lines: &[Value]) {
    let logged = format!("{lines:?}");
    for secret in [PERSON, ACCESS_TOKEN, "ExponentPushToken", "0193f6a0", "a1"] {
        assert!(!logged.contains(secret), "{secret} logged: {logged}");
    }
}

#[tokio::test]
async fn a_run_deletes_the_token_of_a_phone_without_the_app_and_counts_the_rest() {
    let (database, pools) = database().await;

    let (run, lines) = run(&pools, "receipts.json").await;

    run.unwrap();
    assert_eq!(
        lines.iter().map(|line| &line["fields"]).collect::<Vec<_>>(),
        [
            &json!({"message": "the receipts of the notifications were read", "delivered": 0,
                    "unregistered": 1, "tokens_deleted": 1, "not_ready": 1, "expired": 0}),
            &json!({"message": "notifications sent were not delivered",
                    "code": "message_rate_exceeded", "count": 1}),
        ]
    );
    assert_says_nobody(&lines);
    let tokens = "SELECT string_agg(token, ' ' ORDER BY token) FROM barras.device_tokens";
    assert_eq!(
        database.psql(tokens),
        "ExponentPushToken[e2e-2] ExponentPushToken[e2e-3]"
    );
    assert_eq!(
        database.psql("SELECT id FROM barras.push_tickets"),
        "0193f6a0-0000-7000-8000-000000000003"
    );
}

#[tokio::test]
async fn an_access_token_refused_fails_the_run_by_its_code_and_forgets_nothing() {
    let (database, pools) = database().await;

    let (run, lines) = run(&pools, "receipts_refused.json").await;

    let error = run.unwrap_err();
    assert_eq!(error.code(), "PUSH_UNAVAILABLE");
    assert_says_nobody(&lines);
    assert_eq!(
        database.psql("SELECT count(*) FROM barras.push_tickets"),
        "3"
    );
}
