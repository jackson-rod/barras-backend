//! What barras-ingest's runner keeps in Postgres, against a real one in a container of each
//! test's own: the runs of `barras.ingest_runs`, recorded when they start and when they end, a
//! job's last success, and the pruning of old runs; and a job's lock, contended by two pools as
//! by two instances, freed by its release and by the end of its session, which the server probes
//! so that a holder that died without a word frees it within half a minute.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use barras_adapter_postgres::{
    DatabaseUnavailable, DatabaseUrl, IngestRun, IngestRuns, IngestRunsError, JobLock,
    JobLockError, JobLocks, Keepalives, NewRun, Pools, RunEnd, RunState, migrate,
};
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection};
use time::OffsetDateTime;
use uuid::Uuid;

/// What a test keeps secret; no error may show it.
const PASSWORD: &str = "hunter2-secret";

const JOB: &str = "sample";

/// The instance that records every run of a test.
const INSTANCE: Uuid = Uuid::from_u128(0x0193_d1c5_7b2e_7a40_8f3e_5c1d_2b4a_6e70);

const NINETY_DAYS: Duration = Duration::from_secs(90 * 24 * 60 * 60);

fn pools_for(url: &DatabaseUrl) -> Pools {
    Pools::new("barras-ingest", url, url, NonZeroU32::new(4).unwrap())
}

/// A Postgres of the test's own with every migration applied, and pools on it.
async fn database() -> (PostgresContainer, Pools) {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    migrate(&url).await.unwrap();
    let pools = pools_for(&url);
    (container, pools)
}

/// A Postgres of the test's own, and two pools on it, as two instances of barras-ingest have.
async fn two_instances() -> (PostgresContainer, Pools, Pools) {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    (container, pools_for(&url), pools_for(&url))
}

async fn connect(container: &PostgresContainer) -> PgConnection {
    PgConnection::connect(container.url()).await.unwrap()
}

/// The lock of `job`, taken through `locks` once it is free, within 5 seconds: the server ends
/// a session whose connection has closed when it reads the closed socket, a moment later.
async fn take_once_free(locks: &JobLocks, job: &str) -> JobLock {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(lock) = locks.try_lock(job).await.unwrap() {
            return lock;
        }
        assert!(Instant::now() < deadline, "the lock of {job} stayed held");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A time of a whole second: Postgres keeps microseconds, so it reads back as it was written.
fn at(unix_seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(unix_seconds).unwrap()
}

fn new_run(job: &str, started_at: OffsetDateTime) -> NewRun<'_> {
    NewRun {
        job,
        attempt: 1,
        slot: started_at,
        started_at,
        instance: INSTANCE,
    }
}

/// A run of `job` that started at `started_at` and, unless `end` is `None`, ended a minute later.
async fn record(
    runs: &IngestRuns,
    job: &str,
    started_at: OffsetDateTime,
    end: Option<RunEnd>,
) -> Uuid {
    let id = runs.start(&new_run(job, started_at)).await.unwrap();
    if let Some(end) = end {
        let finished_at = started_at + time::Duration::MINUTE;
        runs.finish(id, end, finished_at).await.unwrap();
    }
    id
}

/// What the table holds of a run: its outcome, its error code and when it ended.
async fn columns(
    container: &PostgresContainer,
    id: Uuid,
) -> (String, Option<String>, Option<OffsetDateTime>) {
    sqlx::query_as("SELECT outcome, error_code, finished_at FROM barras.ingest_runs WHERE id = $1")
        .bind(id)
        .fetch_one(&mut connect(container).await)
        .await
        .unwrap()
}

/// The runs the table holds, oldest first.
async fn ids(container: &PostgresContainer) -> Vec<Uuid> {
    sqlx::query_scalar("SELECT id FROM barras.ingest_runs ORDER BY started_at")
        .fetch_all(&mut connect(container).await)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_run_reads_back_as_it_was_recorded_when_it_started_and_when_it_ended() {
    let (_container, pools) = database().await;
    let runs = IngestRuns::new(&pools);
    let started = NewRun {
        job: JOB,
        attempt: 2,
        slot: at(1_765_000_000),
        started_at: at(1_765_000_060),
        instance: INSTANCE,
    };

    let id = runs.start(&started).await.unwrap();
    runs.finish(id, RunEnd::Succeeded, at(1_765_000_090))
        .await
        .unwrap();

    assert_eq!(id.get_version_num(), 7);
    assert_eq!(
        runs.last_success(JOB).await,
        Ok(Some(IngestRun {
            id,
            job: JOB.to_owned(),
            attempt: 2,
            slot: at(1_765_000_000),
            started_at: at(1_765_000_060),
            state: RunState::Ended {
                at: at(1_765_000_090),
                end: RunEnd::Succeeded,
            },
            instance: INSTANCE,
        }))
    );
}

#[tokio::test]
async fn each_end_is_written_with_its_outcome_and_only_a_failure_with_its_code() {
    let (container, pools) = database().await;
    let runs = IngestRuns::new(&pools);
    let failure = RunEnd::Failed {
        code: "SOURCE_UNAVAILABLE".to_owned(),
    };

    let running = record(&runs, JOB, at(100), None).await;
    let succeeded = record(&runs, JOB, at(200), Some(RunEnd::Succeeded)).await;
    let failed = record(&runs, JOB, at(300), Some(failure)).await;
    let interrupted = record(&runs, JOB, at(400), Some(RunEnd::Interrupted)).await;

    assert_eq!(
        columns(&container, running).await,
        ("running".to_owned(), None, None)
    );
    assert_eq!(
        columns(&container, succeeded).await,
        ("succeeded".to_owned(), None, Some(at(260)))
    );
    assert_eq!(
        columns(&container, failed).await,
        (
            "failed".to_owned(),
            Some("SOURCE_UNAVAILABLE".to_owned()),
            Some(at(360))
        )
    );
    assert_eq!(
        columns(&container, interrupted).await,
        ("interrupted".to_owned(), None, Some(at(460)))
    );
}

#[tokio::test]
async fn the_end_of_a_run_is_recorded_once() {
    let (container, pools) = database().await;
    let runs = IngestRuns::new(&pools);
    let id = record(&runs, JOB, at(100), Some(RunEnd::Interrupted)).await;

    let again = runs.finish(id, RunEnd::Succeeded, at(200)).await;
    let unknown = runs
        .finish(Uuid::now_v7(), RunEnd::Succeeded, at(200))
        .await;

    assert_eq!(again, Err(IngestRunsError::NotRunning));
    assert_eq!(unknown, Err(IngestRunsError::NotRunning));
    assert_eq!(
        columns(&container, id).await,
        ("interrupted".to_owned(), None, Some(at(160)))
    );
}

#[tokio::test]
async fn a_jobs_last_success_is_the_one_that_started_last() {
    let (_container, pools) = database().await;
    let runs = IngestRuns::new(&pools);
    record(&runs, JOB, at(1_000), Some(RunEnd::Succeeded)).await;
    let latest = record(&runs, JOB, at(3_000), Some(RunEnd::Succeeded)).await;
    // Recorded after the latest, and started before it.
    record(&runs, JOB, at(2_000), Some(RunEnd::Succeeded)).await;
    let failure = RunEnd::Failed {
        code: "SOURCE_TIMEOUT".to_owned(),
    };
    record(&runs, JOB, at(4_000), Some(failure.clone())).await;
    record(&runs, JOB, at(5_000), Some(RunEnd::Interrupted)).await;
    record(&runs, JOB, at(6_000), None).await;
    record(&runs, "another_job", at(7_000), Some(RunEnd::Succeeded)).await;
    record(&runs, "failing_job", at(8_000), Some(failure)).await;

    let last = runs.last_success(JOB).await.unwrap().unwrap();

    assert_eq!(last.id, latest);
    assert_eq!(last.started_at, at(3_000));
    assert_eq!(runs.last_success("failing_job").await, Ok(None));
    assert_eq!(runs.last_success("unknown_job").await, Ok(None));
}

#[tokio::test]
async fn pruning_deletes_the_runs_that_started_before_the_age_ended_or_not() {
    let (container, pools) = database().await;
    let runs = IngestRuns::new(&pools);
    let now = OffsetDateTime::now_utc();
    let days_ago = |days| now - time::Duration::days(days);
    record(&runs, JOB, days_ago(100), Some(RunEnd::Succeeded)).await;
    // A run whose instance died before it could record the end.
    record(&runs, JOB, days_ago(91), None).await;
    let recent = record(&runs, JOB, days_ago(89), Some(RunEnd::Interrupted)).await;
    let running = record(&runs, JOB, now, None).await;

    let pruned = runs.prune(NINETY_DAYS).await;

    assert_eq!(pruned, Ok(2));
    assert_eq!(ids(&container).await, [recent, running]);
    assert_eq!(runs.prune(NINETY_DAYS).await, Ok(0));
}

#[tokio::test]
async fn the_table_refuses_an_outcome_that_no_run_reads_as() {
    let (container, _pools) = database().await;

    let refused = sqlx::query(
        "INSERT INTO barras.ingest_runs (id, job, attempt, slot, started_at, outcome, instance) \
         VALUES ($1, 'sample', 1, now(), now(), 'paused', $1)",
    )
    .bind(Uuid::now_v7())
    .execute(&mut connect(&container).await)
    .await
    .unwrap_err();

    let refusal = refused.as_database_error().unwrap();
    assert_eq!(refusal.code().as_deref(), Some("23514"));
    assert_eq!(refusal.constraint(), Some("ingest_runs_outcome_check"));
}

#[tokio::test]
async fn a_database_out_of_reach_is_a_fixed_sentence_without_the_credentials() {
    let url = format!(
        "postgres://barras:{PASSWORD}@127.0.0.1:{}/barras",
        closed_port()
    );
    let runs = IngestRuns::new(&pools_for(&DatabaseUrl::parse(&url).unwrap()));

    let error = runs.last_success(JOB).await.unwrap_err();

    assert_eq!(
        error,
        IngestRunsError::Database(DatabaseUnavailable::NoConnectionInTime)
    );
    assert_eq!(
        error.to_string(),
        "cannot use barras.ingest_runs: no connection within 2 seconds"
    );
    assert!(!format!("{error:?}").contains(PASSWORD));
}

#[tokio::test]
async fn a_jobs_lock_taken_through_one_pool_is_refused_to_another_and_to_its_own() {
    let (_container, pools, others) = two_instances().await;
    let locks = JobLocks::new(&pools);
    let other_locks = JobLocks::new(&others);

    let held = locks.try_lock(JOB).await.unwrap();

    assert!(held.is_some());
    assert!(other_locks.try_lock(JOB).await.unwrap().is_none());
    // Each lock is held by a session of its own, so the pool that holds it is refused too.
    assert!(locks.try_lock(JOB).await.unwrap().is_none());
    assert!(other_locks.try_lock("another_job").await.unwrap().is_some());
}

#[tokio::test]
async fn a_jobs_lock_is_the_two_key_lock_of_the_namespace_and_the_hash_of_its_name() {
    let (container, pools, _) = two_instances().await;
    let _held = JobLocks::new(&pools).try_lock(JOB).await.unwrap().unwrap();

    let held: Vec<(i64, i64, i16, bool)> = sqlx::query_as(
        "SELECT classid::bigint, objid::bigint, objsubid, granted FROM pg_locks \
         WHERE locktype = 'advisory'",
    )
    .fetch_all(&mut connect(&container).await)
    .await
    .unwrap();

    // `BARR` in ASCII, then the FNV-1a hash of `sample`, which Postgres shows unsigned; and 2, the
    // two-key form.
    assert_eq!(held, [(0x4241_5252, 0x96e3_82a7, 2, true)]);
}

#[tokio::test]
async fn the_server_probes_a_held_locks_session_after_10_silent_seconds_3_times_5_seconds_apart() {
    let (_container, pools, _) = two_instances().await;
    let mut lock = JobLocks::new(&pools).try_lock(JOB).await.unwrap().unwrap();

    let keepalives = lock.keepalives().await;

    // So the server ends the session of a holder that died without a word, and frees its lock,
    // within 10 + 3 × 5 = 25 seconds.
    assert_eq!(
        keepalives,
        Ok(Keepalives {
            idle_seconds: 10,
            interval_seconds: 5,
            count: 3,
        })
    );
}

#[tokio::test]
async fn a_released_lock_is_free_for_another_pool_at_once() {
    let (_container, pools, others) = two_instances().await;
    let lock = JobLocks::new(&pools).try_lock(JOB).await.unwrap().unwrap();

    lock.release().await.unwrap();

    assert!(
        JobLocks::new(&others)
            .try_lock(JOB)
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn a_lock_dropped_with_its_connection_is_freed_for_another_pool() {
    let (_container, pools, others) = two_instances().await;
    let other_locks = JobLocks::new(&others);
    let lock = JobLocks::new(&pools).try_lock(JOB).await.unwrap().unwrap();
    assert!(other_locks.try_lock(JOB).await.unwrap().is_none());

    drop(lock);

    take_once_free(&other_locks, JOB).await;
}

#[tokio::test]
async fn a_lock_whose_session_the_server_ended_is_free_found_lost_and_its_release_fails() {
    let (container, pools, others) = two_instances().await;
    let mut lock = JobLocks::new(&pools).try_lock(JOB).await.unwrap().unwrap();
    let held = lock.check().await;
    let ended: bool = sqlx::query_scalar(
        "SELECT pg_terminate_backend(pid) FROM pg_locks WHERE locktype = 'advisory'",
    )
    .fetch_one(&mut connect(&container).await)
    .await
    .unwrap();
    assert!(ended);

    take_once_free(&JobLocks::new(&others), JOB).await;
    let checked = lock.check().await;
    let released = lock.release().await;

    assert_eq!(held, Ok(()));
    assert!(matches!(checked, Err(JobLockError::Lost(_))), "{checked:?}");
    assert!(
        matches!(released, Err(JobLockError::Release(_))),
        "{released:?}"
    );
}

#[tokio::test]
async fn a_lock_that_cannot_be_asked_for_is_a_fixed_sentence_without_the_credentials() {
    let url = format!(
        "postgres://barras:{PASSWORD}@127.0.0.1:{}/barras",
        closed_port()
    );
    let locks = JobLocks::new(&pools_for(&DatabaseUrl::parse(&url).unwrap()));

    let Err(error) = locks.try_lock(JOB).await else {
        panic!("the lock was asked for without a database");
    };

    assert_eq!(
        error,
        JobLockError::Take(DatabaseUnavailable::NoConnectionInTime)
    );
    assert_eq!(
        error.to_string(),
        "cannot take the job's lock: no connection within 2 seconds"
    );
    assert!(!format!("{error:?}").contains(PASSWORD));
}
