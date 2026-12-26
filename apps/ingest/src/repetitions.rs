//! The job that records what people asked to repeat every month, `record_repetitions` (BAR-43 spec
//! §3.17; BAR-115 plan R5 to R8; ADR-0059): capital's `RecordRepetitions` each hour, since a day
//! starts at another hour in each zone.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_capital::application::RecordRepetitions as Record;
use barras_capital::ports::RepetitionStore;
use barras_kernel::{AppError, Clock};
use tokio_util::sync::CancellationToken;

/// How often the job looks for the ones whose day has come.
const EVERY: Duration = Duration::from_secs(60 * 60);

/// Records each repetition whose day has come where its person is, at the time of its clock, every
/// hour, with the standard retries and deadline. A run done twice, or beside another, records
/// nothing the second time.
pub struct RecordRepetitions {
    record: Record,
}

impl RecordRepetitions {
    /// The job on the repetitions of `repetitions`, at the time `clock` gives when it runs.
    pub fn new(repetitions: Arc<dyn RepetitionStore>, clock: Arc<dyn Clock>) -> Self {
        Self {
            record: Record { repetitions, clock },
        }
    }
}

#[async_trait]
impl Job for RecordRepetitions {
    fn name(&self) -> &'static str {
        "record_repetitions"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Every(EVERY)
    }

    /// Each month of each repetition is a transaction of the database of its own, which also moves
    /// its next day on. So a run the shutdown or the deadline cuts short, which after days down may
    /// have many to record, keeps what it finished, drops the step it was in whole, and leaves the
    /// rest due for its retry or the next hour's run.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let run = self
            .record
            .execute()
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        // Counts alone: whose they were, and how much, stays out of the logs.
        tracing::info!(
            recorded = run.transactions,
            passed_over = run.passed_over,
            "what repeats every month was recorded"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_adapter_postgres::CapitalRepetitionRepository;
    use barras_kernel::SystemClock;

    use super::*;
    use crate::tests::closed_pools;

    #[tokio::test]
    async fn the_job_records_what_repeats_each_hour_with_the_standard_retries_and_deadline() {
        let job = RecordRepetitions::new(
            Arc::new(CapitalRepetitionRepository::new(&closed_pools().await)),
            Arc::new(SystemClock),
        );

        assert_eq!(job.name(), "record_repetitions");
        assert_eq!(job.schedule(), Schedule::Every(Duration::from_secs(3_600)));
        assert_eq!(job.retry_policy(), RetryPolicy::STANDARD);
        assert_eq!(job.deadline(), STANDARD_DEADLINE);
    }
}
