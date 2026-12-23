//! The job of the capital snapshots (BAR-25 plan S6): each night it writes what everyone holds as
//! the capital of the day that just ended, through capital's use case. The changes Home shows
//! compare with these rows, and a day missed is never rebuilt (ADR-0043). An investment that follows
//! an instrument counts at what the market closed that day at (ADR-0049).

use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_capital::application::RecordSnapshots;
use barras_capital::ports::SnapshotStore;
use barras_kernel::{AppError, Clock, bogota_date};
use barras_markets::application::GetDayCloses;
use barras_markets::ports::BarStore;
use time::macros::time;
use tokio_util::sync::CancellationToken;

use crate::day_closes::MarketCloses;

/// Writes everyone's capital of the day before, each day at 00:05 in Bogotá. A person's day is
/// written once, so a run done twice adds only the people without a row.
pub struct CapitalSnapshots {
    record: RecordSnapshots,
    clock: Arc<dyn Clock>,
}

impl CapitalSnapshots {
    /// The job that writes to `snapshots`, at the closes of `bars`, its day the one `clock` gives
    /// when it runs.
    pub fn new(
        snapshots: Arc<dyn SnapshotStore>,
        bars: Arc<dyn BarStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let closes = Arc::new(MarketCloses(GetDayCloses { bars }));
        Self {
            record: RecordSnapshots { closes, snapshots },
            clock,
        }
    }
}

#[async_trait]
impl Job for CapitalSnapshots {
    fn name(&self) -> &'static str {
        "capital_snapshots"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(00:05))
    }

    /// The clock is read once, so a run that crosses midnight writes one day. The shutdown does not
    /// cut a run short: each batch is one statement, so a run aborted at the end of the runner's
    /// grace leaves whole people, and the next one writes the rest (BAR-25 plan S4, S5).
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let recorded = self
            .record
            .execute(bogota_date(self.clock.now()))
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        // A count alone: who they are and what they hold stays out of the logs.
        if recorded.left_out > 0 {
            tracing::warn!(
                day = %recorded.day,
                people = recorded.left_out,
                "people were left out of the capital snapshots"
            );
        }
        tracing::info!(
            day = %recorded.day,
            rows = recorded.rows,
            "the capital snapshots were written"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_postgres::{CapitalSnapshotRepository, MarketsBarRepository};
    use barras_kernel::SystemClock;

    use super::*;
    use crate::tests::closed_pools;

    async fn job_on_a_closed_pool() -> CapitalSnapshots {
        let pools = closed_pools().await;
        CapitalSnapshots::new(
            Arc::new(CapitalSnapshotRepository::new(&pools)),
            Arc::new(MarketsBarRepository::new(&pools)),
            Arc::new(SystemClock),
        )
    }

    #[tokio::test]
    async fn the_job_writes_the_capital_snapshots_each_day_at_5_past_midnight_in_bogota() {
        let job = job_on_a_closed_pool().await;

        assert_eq!(job.name(), "capital_snapshots");
        assert_eq!(job.schedule(), Schedule::Daily(time!(00:05)));
    }

    #[tokio::test]
    async fn a_run_the_database_cannot_answer_fails_with_the_use_cases_code() {
        let job = job_on_a_closed_pool().await;

        let error = job.run(CancellationToken::new()).await.unwrap_err();

        assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
    }
}
