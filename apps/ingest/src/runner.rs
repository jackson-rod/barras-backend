//! The job runner's ports, bridged to the Postgres adapter (BAR-6 spec §3.1, §4.5): adapters do
//! not depend on each other, so the composition root hands each call of a port to the adapter,
//! one for one, and the adapter's answer back in the runner's terms. A failure of the adapter is
//! the source of the runner's `PortError`, its sentence holding no credential.

use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_jobs::{self as runner, HeldLock, PortError};
use barras_adapter_postgres::{self as postgres, IngestRuns, JobLocks, Pools};
use barras_kernel::SystemClock;
use time::OffsetDateTime;
use uuid::Uuid;

/// The runner's ports on the database of `pools`, and the system's clock.
pub(crate) fn ports(pools: &Pools) -> runner::Ports {
    runner::Ports {
        locks: Arc::new(Locks(JobLocks::new(pools))),
        runs: Arc::new(Runs(IngestRuns::new(pools))),
        clock: Arc::new(SystemClock),
    }
}

/// Each job's lock: the adapter's advisory lock, on a connection of its own.
struct Locks(JobLocks);

#[async_trait]
impl runner::JobLock for Locks {
    async fn try_lock(&self, job: &str) -> Result<Option<Box<dyn HeldLock>>, PortError> {
        let taken = self.0.try_lock(job).await.map_err(PortError::new)?;
        Ok(taken.map(|lock| Box::new(Held(lock)) as Box<dyn HeldLock>))
    }
}

/// A lock the adapter holds: dropped unreleased, it closes its connection, which frees it.
struct Held(postgres::JobLock);

#[async_trait]
impl HeldLock for Held {
    async fn check(&mut self) -> Result<(), PortError> {
        self.0.check().await.map_err(PortError::new)
    }

    async fn release(self: Box<Self>) -> Result<(), PortError> {
        self.0.release().await.map_err(PortError::new)
    }
}

/// The record of the runs: the adapter's `barras.ingest_runs`.
struct Runs(IngestRuns);

#[async_trait]
impl runner::RunLog for Runs {
    async fn start(&self, run: &runner::NewRun<'_>) -> Result<Uuid, PortError> {
        self.0.start(&new_run(run)).await.map_err(PortError::new)
    }

    async fn finish(
        &self,
        id: Uuid,
        end: runner::RunEnd,
        finished_at: OffsetDateTime,
    ) -> Result<(), PortError> {
        self.0
            .finish(id, run_end(end), finished_at)
            .await
            .map_err(PortError::new)
    }

    async fn last_success(&self, job: &str) -> Result<Option<OffsetDateTime>, PortError> {
        let last = self.0.last_success(job).await.map_err(PortError::new)?;
        Ok(last.map(|run| run.slot))
    }
}

/// The runner's run as it starts, in the adapter's terms: the same fields.
fn new_run<'a>(run: &runner::NewRun<'a>) -> postgres::NewRun<'a> {
    postgres::NewRun {
        job: run.job,
        attempt: run.attempt,
        slot: run.slot,
        started_at: run.started_at,
        instance: run.instance,
    }
}

/// How the runner says a run ended, in the adapter's terms.
fn run_end(end: runner::RunEnd) -> postgres::RunEnd {
    match end {
        runner::RunEnd::Succeeded => postgres::RunEnd::Succeeded,
        runner::RunEnd::Failed { code } => postgres::RunEnd::Failed {
            code: code.to_owned(),
        },
        runner::RunEnd::Interrupted => postgres::RunEnd::Interrupted,
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use barras_adapter_postgres::{DatabaseUnavailable, IngestRunsError, JobLockError};

    use super::*;
    use crate::tests::closed_pools;

    /// The instance that records every run of a test.
    const INSTANCE: Uuid = Uuid::from_u128(0x0193_d1c5_7b2e_7a40_8f3e_5c1d_2b4a_6e70);

    /// A run's id, which no run has.
    const UNKNOWN_RUN: Uuid = Uuid::from_u128(0x0193_d1c5_7b2e_7a40_8f3e_5c1d_2b4a_6e71);

    fn at(unix_seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(unix_seconds).unwrap()
    }

    fn sample_run() -> runner::NewRun<'static> {
        runner::NewRun {
            job: "sample",
            attempt: 3,
            slot: at(1_765_000_000),
            started_at: at(1_765_000_042),
            instance: INSTANCE,
        }
    }

    /// The adapter's error behind `error`, a port's.
    fn cause<T: Error + 'static>(error: &PortError) -> Option<&T> {
        error.source()?.downcast_ref()
    }

    #[test]
    fn a_run_that_starts_is_the_same_run_for_the_adapter() {
        let run = new_run(&sample_run());

        assert_eq!(
            run,
            postgres::NewRun {
                job: "sample",
                attempt: 3,
                slot: at(1_765_000_000),
                started_at: at(1_765_000_042),
                instance: INSTANCE,
            }
        );
    }

    #[test]
    fn each_end_of_a_run_is_the_same_end_for_the_adapter() {
        for (end, recorded) in [
            (runner::RunEnd::Succeeded, postgres::RunEnd::Succeeded),
            (
                runner::RunEnd::Failed {
                    code: "PROVIDER_TIMEOUT",
                },
                postgres::RunEnd::Failed {
                    code: "PROVIDER_TIMEOUT".to_owned(),
                },
            ),
            (runner::RunEnd::Interrupted, postgres::RunEnd::Interrupted),
        ] {
            assert_eq!(run_end(end), recorded, "{end:?}");
        }
    }

    #[tokio::test]
    async fn a_lock_that_cannot_be_asked_for_fails_the_port_with_the_adapters_sentence() {
        let locks = ports(&closed_pools().await).locks;

        let Err(error) = locks.try_lock("sample").await else {
            panic!("a lock was taken on a closed pool");
        };

        assert_eq!(
            cause::<JobLockError>(&error),
            Some(&JobLockError::Take(DatabaseUnavailable::PoolClosed))
        );
    }

    #[tokio::test]
    async fn a_record_that_cannot_be_written_or_read_fails_the_port_with_the_adapters_sentence() {
        let runs = ports(&closed_pools().await).runs;

        let failures = [
            runs.start(&sample_run()).await.map(drop),
            runs.finish(UNKNOWN_RUN, runner::RunEnd::Succeeded, at(1_765_000_100))
                .await,
            runs.last_success("sample").await.map(drop),
        ];

        for failure in failures {
            let error = failure.unwrap_err();
            assert_eq!(
                cause::<IngestRunsError>(&error),
                Some(&IngestRunsError::Database(DatabaseUnavailable::PoolClosed))
            );
        }
    }
}
