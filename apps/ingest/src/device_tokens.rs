//! The job that deletes the push tokens of the sessions ended, `prune_device_tokens` (BAR-31 plan
//! S10): settings' `PruneDeviceTokens` each day at 03:30 in Bogotá, after `prune_ingest_runs`. A
//! token falls silent with its session at once, since a notification is sent to live sessions
//! alone; this job only takes its row away, within a day (BAR-97 spec §3.15). It forgets the tickets too
//! old to have a receipt too, since it runs whether Expo is configured or not (BAR-57 plan R11).

use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_kernel::{AppError, Clock};
use barras_settings::application::PruneDeviceTokens;
use barras_settings::ports::{DeviceTokenStore, PushTicketStore};
use time::macros::time;
use tokio_util::sync::CancellationToken;

/// Deletes the push tokens of the sessions no longer live at the time of its clock, each day at
/// 03:30 in Bogotá, with the standard retries and deadline. A run done twice deletes nothing the
/// second time.
pub struct PrunePushTokens {
    prune: PruneDeviceTokens,
}

impl PrunePushTokens {
    /// The job on the tokens of `tokens` and the tickets of `tickets`, judged live at the time `clock` gives when it runs.
    pub fn new(
        tokens: Arc<dyn DeviceTokenStore>,
        tickets: Arc<dyn PushTicketStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            prune: PruneDeviceTokens {
                tokens,
                tickets,
                clock,
            },
        }
    }
}

#[async_trait]
impl Job for PrunePushTokens {
    fn name(&self) -> &'static str {
        "prune_device_tokens"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(03:30))
    }

    /// Two statements, which the shutdown does not cut short: they get the runner's grace.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let deleted = self
            .prune
            .execute()
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        // Counts alone: whose tokens they were stays out of the logs.
        tracing::info!(
            deleted = deleted.tokens,
            old_tickets = deleted.tickets,
            "the push tokens of ended sessions were deleted"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_adapter_postgres::{DeviceTokenRepository, PushTicketRepository};
    use barras_identity::domain::session::SessionLifetimes;
    use barras_kernel::SystemClock;

    use super::*;
    use crate::tests::closed_pools;

    #[tokio::test]
    async fn the_job_prunes_the_push_tokens_each_day_at_half_past_3_with_the_standard_retries_and_deadline()
     {
        let pools = closed_pools().await;
        let job = PrunePushTokens::new(
            Arc::new(DeviceTokenRepository::new(
                &pools,
                SessionLifetimes::STANDARD,
            )),
            Arc::new(PushTicketRepository::new(&pools)),
            Arc::new(SystemClock),
        );

        assert_eq!(job.name(), "prune_device_tokens");
        assert_eq!(job.schedule(), Schedule::Daily(time!(03:30)));
        assert_eq!(job.retry_policy(), RetryPolicy::STANDARD);
        assert_eq!(job.deadline(), STANDARD_DEADLINE);
    }
}
