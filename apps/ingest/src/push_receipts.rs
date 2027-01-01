//! The job that reads what became of the notifications sent, `read_push_receipts` (BAR-57 plan R11;
//! ADR-0044): settings' `ReadPushReceipts` every 15 minutes, the time Expo takes to have a receipt.
//! A phone the app was deleted from answers only there, and its token is deleted. It runs while Expo
//! is configured alone.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_adapter_postgres::{DeviceTokenRepository, Pools, PushTicketRepository};
use barras_identity::domain::session::SessionLifetimes;
use barras_kernel::{AppError, Clock};
use barras_settings::application::ReadPushReceipts;
use barras_settings::ports::PushReceipts;
use tokio_util::sync::CancellationToken;

const EVERY: Duration = Duration::from_secs(15 * 60);

/// Reads the receipts that are ready, with the standard retries and deadline. A run done twice reads
/// only what the first one left.
pub struct ReadReceipts {
    read: ReadPushReceipts,
}

impl ReadReceipts {
    pub fn new(pools: &Pools, receipts: Arc<dyn PushReceipts>, clock: Arc<dyn Clock>) -> Self {
        Self {
            read: ReadPushReceipts {
                tickets: Arc::new(PushTicketRepository::new(pools)),
                receipts,
                tokens: Arc::new(DeviceTokenRepository::new(
                    pools,
                    SessionLifetimes::STANDARD,
                )),
                clock,
            },
        }
    }
}

#[async_trait]
impl Job for ReadReceipts {
    fn name(&self) -> &'static str {
        "read_push_receipts"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Every(EVERY)
    }

    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        let report = self.read.execute(&|| cancel.is_cancelled()).await;
        // Counts and codes alone: whose phones they were stays out of the logs.
        tracing::info!(
            delivered = report.delivered,
            unregistered = report.unregistered,
            tokens_deleted = report.tokens_deleted,
            not_ready = report.not_ready,
            expired = report.expired,
            "the receipts of the notifications were read"
        );
        for (code, count) in report.refused {
            tracing::warn!(code, count, "notifications sent were not delivered");
        }
        match report.failure {
            Some(error) => Err(JobError::with_source(error.code(), error)),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_kernel::SystemClock;
    use barras_settings::testing::Fakes;

    use super::*;
    use crate::tests::closed_pools;

    #[tokio::test]
    async fn the_receipts_are_read_every_15_minutes_with_the_standard_retries_and_deadline() {
        let pools = closed_pools().await;
        let job = ReadReceipts::new(&pools, Fakes::default().receipts, Arc::new(SystemClock));

        assert_eq!(job.name(), "read_push_receipts");
        assert_eq!(job.schedule(), Schedule::Every(EVERY));
        assert_eq!(job.retry_policy(), RetryPolicy::STANDARD);
        assert_eq!(job.deadline(), STANDARD_DEADLINE);
    }
}
