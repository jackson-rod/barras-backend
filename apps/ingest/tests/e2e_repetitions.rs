//! The job that records what repeats every month, run in process against a Postgres container of
//! each test's own and a clock the test sets (BAR-43 spec §3.17; BAR-115 plan R5 to R8): what a run
//! records after days down, what it passes over and logs, what a run cut short keeps, and its code
//! when the database cannot answer. The calendar is the module's tests', the races
//! `int_repetitions`', the rights of its role `int_roles`', and the runner's part the sample job's.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use barras_adapter_jobs::Job;
use barras_adapter_postgres::{CapitalRepetitionRepository, DatabaseUrl, Pools, migrate};
use barras_ingest::repetitions::RecordRepetitions;
use barras_kernel::FixedClock;
use barras_testkit::{PostgresContainer, closed_port};
use serde_json::json;
use time::OffsetDateTime;
use time::macros::datetime;
use tokio_util::sync::CancellationToken;

use crate::support::logged;

/// The time each run happens at: a slot of the job's.
const NOW: OffsetDateTime = datetime!(2026-12-21 04:00 -5);

/// Two people with an account each, in the order of their repetitions: Ana's rent of the 5th, owed
/// since November, and Bea's of the 21st, whose day has come.
const TWO_RENTS: &str = "\
    INSERT INTO barras.users (id, email, role, created_at) VALUES \
        ('01900000-0000-7000-8000-0000000000a1', 'ana@example.com', 'trader', now()), \
        ('01900000-0000-7000-8000-0000000000b1', 'bea@example.com', 'trader', now()); \
    INSERT INTO barras.accounts \
        (id, user_id, name, kind, currency, balance, created_at, updated_at) VALUES \
        ('01900000-0000-7000-8000-0000000000a2', '01900000-0000-7000-8000-0000000000a1', \
         'Cuenta', 'cash', 'COP', 1000, now(), now()), \
        ('01900000-0000-7000-8000-0000000000b2', '01900000-0000-7000-8000-0000000000b1', \
         'Cuenta', 'cash', 'COP', 1000, now(), now()); \
    INSERT INTO barras.repetitions \
        (id, user_id, account_id, kind, amount, category_code, note, day, next_on, created_at, \
         updated_at) VALUES \
        ('01900000-0000-7000-8000-0000000000a3', '01900000-0000-7000-8000-0000000000a1', \
         '01900000-0000-7000-8000-0000000000a2', 'expense', 98765432109876.54, 'housing', \
         'Ana', 5, '2026-11-05', now(), now()), \
        ('01900000-0000-7000-8000-0000000000b3', '01900000-0000-7000-8000-0000000000b1', \
         '01900000-0000-7000-8000-0000000000b2', 'expense', 7, 'housing', \
         'Bea', 21, '2026-12-21', now(), now())";

/// What was recorded, whose note says whose it is, with its time in Bogotá.
const RECORDED: &str = "SELECT string_agg(note || ' ' || \
         to_char(occurred_at AT TIME ZONE 'America/Bogota', 'YYYY-MM-DD HH24:MI'), ', ' \
         ORDER BY note, occurred_at) \
     FROM barras.transactions WHERE repeated";

async fn database(setup: &str) -> (PostgresContainer, Pools) {
    let database = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(database.url()).unwrap();
    migrate(&url).await.unwrap();
    database.psql(setup);
    let pools = Pools::new("e2e_repetitions", &url, &url, NonZeroU32::new(2).unwrap());
    (database, pools)
}

fn job_on(pools: &Pools) -> RecordRepetitions {
    RecordRepetitions::new(
        Arc::new(CapitalRepetitionRepository::new(pools)),
        Arc::new(FixedClock::new(NOW)),
    )
}

#[tokio::test]
async fn a_run_records_every_month_owed_once_and_logs_counts_alone() {
    // Bea's account cannot hold the result, so she waits, and Ana's months do not wait for her.
    let (database, pools) = database(TWO_RENTS).await;
    database.psql(
        "UPDATE barras.accounts SET balance = -999999999999999999.99 \
         WHERE user_id = '01900000-0000-7000-8000-0000000000b1'",
    );

    let (run, lines) = logged(job_on(&pools).run(CancellationToken::new())).await;

    run.unwrap();
    let recorded = "Ana 2026-11-05 00:00, Ana 2026-12-05 00:00";
    assert_eq!(database.psql(RECORDED), recorded);
    let next = "SELECT string_agg(next_on::text, ', ' ORDER BY id) FROM barras.repetitions";
    assert_eq!(database.psql(next), "2027-01-05, 2026-12-21");
    // The whole of the line's fields: two counts, and no person, amount or note.
    let [line] = lines.as_slice() else {
        panic!("not one line: {lines:?}");
    };
    assert_eq!(line["level"], "INFO", "{line}");
    assert_eq!(
        line["fields"],
        json!({
            "message": "what repeats every month was recorded",
            "recorded": 2,
            "passed_over": 1,
        })
    );

    job_on(&pools).run(CancellationToken::new()).await.unwrap();
    assert_eq!(database.psql(RECORDED), recorded);
}

// As the runner does when the shutdown or the deadline has cancelled a run that has not ended: it
// drops it where it is. `psql` holds its thread, so the run has one of its own: on a busy machine it
// would hardly go on between two questions, and its step would be missed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_cut_short_keeps_the_steps_it_finished_and_the_next_records_the_rest() {
    let (database, pools) = database(TWO_RENTS).await;
    database.psql(
        "CREATE FUNCTION barras.wait() RETURNS trigger LANGUAGE plpgsql \
             AS $$ BEGIN PERFORM pg_sleep(4); RETURN NEW; END $$; \
         CREATE TRIGGER wait BEFORE INSERT ON barras.transactions \
             FOR EACH ROW WHEN (NEW.note = 'Bea') EXECUTE FUNCTION barras.wait()",
    );
    let job = job_on(&pools);
    let run = tokio::spawn(async move { job.run(CancellationToken::new()).await });
    let waiting = "SELECT count(*) FROM pg_stat_activity WHERE wait_event = 'PgSleep'";
    while database.psql(waiting) != "1" {
        assert!(!run.is_finished(), "the run ended before its last step");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    run.abort();

    assert!(run.await.unwrap_err().is_cancelled());
    let finished = "Ana 2026-11-05 00:00, Ana 2026-12-05 00:00";
    assert_eq!(database.psql(RECORDED), finished);
    // It waits for the step dropped, whose insert is never committed.
    database.psql("DROP TRIGGER wait ON barras.transactions");
    job_on(&pools).run(CancellationToken::new()).await.unwrap();
    let all = format!("{finished}, Bea 2026-12-21 00:00");
    assert_eq!(database.psql(RECORDED), all);
}

#[tokio::test]
async fn a_run_the_database_cannot_answer_fails_with_the_use_cases_code() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("e2e_repetitions", &url, &url, NonZeroU32::MIN);

    let error = job_on(&pools)
        .run(CancellationToken::new())
        .await
        .unwrap_err();

    assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
}
