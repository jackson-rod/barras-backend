//! The job that erases the drafts no one confirmed, run in process against a Postgres container of
//! each test's own and a clock the test sets (BAR-49 plan R7): which drafts one run erases, what it
//! leaves of them and logs, and its code when the database cannot answer. The batches are the
//! repository's tests', the rights of its role `int_roles`', and the runner's part the sample job's.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_jobs::Job;
use barras_adapter_postgres::{CapitalDraftRepository, DatabaseUrl, Pools, migrate};
use barras_ingest::drafts::ExpireDrafts;
use barras_kernel::FixedClock;
use barras_testkit::{PostgresContainer, closed_port};
use serde_json::json;
use time::OffsetDateTime;
use time::macros::datetime;
use tokio_util::sync::CancellationToken;

use crate::support::logged;

/// The time each run happens at: the job's slot.
const NOW: OffsetDateTime = datetime!(2026-12-21 04:00 -5);

fn job_on(pools: &Pools) -> ExpireDrafts {
    ExpireDrafts::new(
        Arc::new(CapitalDraftRepository::new(pools)),
        Arc::new(FixedClock::new(NOW)),
    )
}

#[tokio::test]
async fn a_run_erases_the_drafts_of_over_30_days_and_logs_a_count_alone() {
    let database = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(database.url()).unwrap();
    migrate(&url).await.unwrap();
    let pools = Pools::new("e2e_drafts", &url, &url, NonZeroU32::new(2).unwrap());
    // The merchant of each draft says when it was read; the last of them is unreadable.
    database.psql(
        "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES (uuidv7(), 'person@example.com', 'trader', now()); \
         INSERT INTO barras.transaction_drafts \
             (id, user_id, source, state, fingerprint, merchant, created_at) \
             SELECT uuidv7(), u.id, 'receipt', state, sha256(age::bytea), \
                    CASE WHEN state = 'ready' THEN age END, \
                    TIMESTAMPTZ '2026-12-21 04:00:00-05' - age::interval \
             FROM barras.users u, \
                  (VALUES ('ready', '30 days 1 second'), ('ready', '90 days'), \
                          ('ready', '30 days'), ('ready', '1 day'), \
                          ('unreadable', '91 days')) AS d (state, age)",
    );

    let (run, lines) = logged(job_on(&pools).run(CancellationToken::new())).await;

    run.unwrap();
    let left = "SELECT string_agg(state || ' ' || coalesce(merchant, '-'), ', ' \
                                  ORDER BY state, merchant) FROM barras.transaction_drafts";
    assert_eq!(
        database.psql(left),
        "expired -, expired -, ready 1 day, ready 30 days, unreadable -"
    );
    // The whole of the line's fields: a count, and no person, draft or merchant.
    let [expired] = lines.as_slice() else {
        panic!("not one line: {lines:?}");
    };
    assert_eq!(expired["level"], "INFO", "{expired}");
    assert_eq!(
        expired["fields"],
        json!({
            "message": "the drafts no one confirmed were erased",
            "expired": 2,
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
    let pools = Pools::new("e2e_drafts", &url, &url, NonZeroU32::MIN);

    let error = job_on(&pools)
        .run(CancellationToken::new())
        .await
        .unwrap_err();

    assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
}
