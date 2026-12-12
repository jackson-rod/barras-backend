//! The job of the binary's own, which keeps `barras.ingest_runs` small: each day it deletes the
//! runs older than 90 days (BAR-6 spec §4.2). Trend scores alone write half a million rows a
//! year.

use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_adapter_postgres::IngestRuns;
use time::macros::time;
use tokio_util::sync::CancellationToken;

/// How long a run is kept (BAR-6 spec §4.2).
const KEPT_FOR: Duration = Duration::from_secs(90 * 24 * 60 * 60);

/// The code of a run that could not delete the old runs: the database could not be used.
const DATABASE_UNAVAILABLE: &str = "DATABASE_UNAVAILABLE";

/// Deletes the runs that started more than 90 days ago, ended or not, each day at 03:00 in
/// Bogotá. A run done twice deletes nothing the second time, as a job's run must allow (spec
/// §3.6).
pub(crate) struct PruneIngestRuns {
    runs: IngestRuns,
}

impl PruneIngestRuns {
    pub(crate) fn new(runs: IngestRuns) -> Self {
        Self { runs }
    }
}

#[async_trait]
impl Job for PruneIngestRuns {
    fn name(&self) -> &'static str {
        "prune_ingest_runs"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(03:00))
    }

    /// One statement, which the shutdown does not cut short: it gets the runner's grace.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let deleted = self
            .runs
            .prune(KEPT_FOR)
            .await
            .map_err(|error| JobError::with_source(DATABASE_UNAVAILABLE, error))?;
        tracing::info!(deleted, "the runs older than 90 days were deleted");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use barras_bootstrap::with_sources;

    use super::*;
    use crate::tests::closed_pools;

    #[tokio::test]
    async fn the_job_prunes_ingest_runs_each_day_at_3_in_bogota() {
        let job = PruneIngestRuns::new(IngestRuns::new(&closed_pools().await));

        assert_eq!(job.name(), "prune_ingest_runs");
        assert_eq!(job.schedule(), Schedule::Daily(time!(03:00)));
        assert_eq!(KEPT_FOR, Duration::from_secs(7_776_000));
    }

    #[tokio::test]
    async fn a_run_the_database_cannot_answer_fails_with_its_code_and_the_adapters_sentence() {
        let job = PruneIngestRuns::new(IngestRuns::new(&closed_pools().await));

        let error = job.run(CancellationToken::new()).await.unwrap_err();

        assert_eq!(error.code(), "DATABASE_UNAVAILABLE");
        assert_eq!(
            with_sources(&error),
            "the run failed with DATABASE_UNAVAILABLE: cannot use barras.ingest_runs: the pool \
             is closed"
        );
    }
}
