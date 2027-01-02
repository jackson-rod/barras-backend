//! The job that deletes the push tokens of the sessions ended, run in process against a Postgres
//! container of each test's own and a clock the test sets (BAR-31 plan S10): which tokens one run
//! deletes, what it logs, and its code when the database cannot answer. Each bound of a session's
//! lifetime is the repository's tests', and the runner's part, the lock, the record and the
//! retries, the sample job's.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_jobs::Job;
use barras_adapter_postgres::{
    DatabaseUrl, DeviceTokenRepository, Pools, PushTicketRepository, migrate,
};
use barras_identity::domain::session::SessionLifetimes;
use barras_ingest::device_tokens::PrunePushTokens;
use barras_kernel::FixedClock;
use barras_testkit::{PostgresContainer, closed_port};
use serde_json::json;
use time::OffsetDateTime;
use time::macros::datetime;
use tokio_util::sync::CancellationToken;

use crate::support::logged;

/// The time each run happens at: the job's slot.
const NOW: OffsetDateTime = datetime!(2026-12-21 03:30 -5);

/// The same time, as SQL writes it.
const SQL_NOW: &str = "TIMESTAMPTZ '2026-12-21 03:30:00-05'";

/// The person of the tests.
const PERSON: &str = "01900000-0000-7000-8000-000000000001";

/// A session of each kind: live, signed out, unused for longer than its idle lifetime, and
/// started longer ago than its absolute lifetime.
const LIVE: &str = "01900000-0000-7000-8000-0000000000a1";
const REVOKED: &str = "01900000-0000-7000-8000-0000000000a2";
const IDLE: &str = "01900000-0000-7000-8000-0000000000a3";
const EXPIRED: &str = "01900000-0000-7000-8000-0000000000a4";

/// The job on `pools`, at `NOW`, with identity's lifetimes, as the binary wires it.
fn job_on(pools: &Pools) -> PrunePushTokens {
    PrunePushTokens::new(
        Arc::new(DeviceTokenRepository::new(
            pools,
            SessionLifetimes::STANDARD,
        )),
        Arc::new(PushTicketRepository::new(pools)),
        Arc::new(FixedClock::new(NOW)),
    )
}

/// A database of the test's own, with every migration applied and `PERSON` in it.
async fn database() -> (PostgresContainer, Pools) {
    let database = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(database.url()).unwrap();
    migrate(&url).await.unwrap();
    let pools = Pools::new("e2e_device_tokens", &url, &url, NonZeroU32::new(2).unwrap());
    database.psql(&format!(
        "INSERT INTO barras.users (id, email, role, created_at) \
         VALUES ('{PERSON}', 'person@example.com', 'trader', now())"
    ));
    (database, pools)
}

/// A session of `PERSON`'s that started and was last used the intervals given before `NOW`, its
/// revocation, if any, a minute before it, and a push token of its own.
fn session_with_a_token(
    database: &PostgresContainer,
    id: &str,
    started: &str,
    used: &str,
    revoked: bool,
) {
    let (revoked_at, revoked_reason) = if revoked {
        (format!("{SQL_NOW} - interval '1 minute'"), "'sign_out'")
    } else {
        ("NULL".to_owned(), "NULL")
    };
    database.psql(&format!(
        "INSERT INTO barras.sessions (id, user_id, created_at, last_used_at, revoked_at, \
                                      revoked_reason) \
         VALUES ('{id}', '{PERSON}', {SQL_NOW} - interval '{started}', \
                 {SQL_NOW} - interval '{used}', {revoked_at}, {revoked_reason}); \
         INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at) \
         VALUES ('{id}', '{PERSON}', 'ExponentPushToken[{id}]', {SQL_NOW})"
    ));
}

#[tokio::test]
async fn a_run_deletes_the_tokens_of_the_revoked_the_idle_and_the_expired_and_keeps_the_live() {
    let (database, pools) = database().await;
    // Each ended session fails one bound of the rule alone.
    session_with_a_token(&database, LIVE, "1 day", "1 hour", false);
    session_with_a_token(&database, REVOKED, "1 day", "1 hour", true);
    session_with_a_token(&database, IDLE, "40 days", "31 days", false);
    session_with_a_token(&database, EXPIRED, "91 days", "1 hour", false);

    // Expo keeps a receipt for 24 hours.
    database.psql(&format!(
        "INSERT INTO barras.push_tickets (id, session_id, sent_at) \
         VALUES ('old', '{LIVE}', {SQL_NOW} - interval '24 hours'), \
                ('fresh', '{LIVE}', {SQL_NOW} - interval '23 hours')"
    ));

    let (run, lines) = logged(job_on(&pools).run(CancellationToken::new())).await;

    run.unwrap();
    assert_eq!(
        database.psql("SELECT session_id FROM barras.device_tokens"),
        LIVE
    );
    assert_eq!(database.psql("SELECT id FROM barras.push_tickets"), "fresh");
    // The whole of the line's fields: two counts, and no person, session or token.
    let [deleted] = lines.as_slice() else {
        panic!("not one line: {lines:?}");
    };
    assert_eq!(deleted["level"], "INFO", "{deleted}");
    assert_eq!(
        deleted["fields"],
        json!({
            "message": "the push tokens of ended sessions were deleted",
            "deleted": 3,
            "old_tickets": 1,
        })
    );
}

#[tokio::test]
async fn a_run_the_database_cannot_answer_fails_with_the_use_cases_code() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("e2e_device_tokens", &url, &url, NonZeroU32::MIN);

    let error = job_on(&pools)
        .run(CancellationToken::new())
        .await
        .unwrap_err();

    assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
}
