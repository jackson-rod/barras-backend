//! The job that deletes the push tokens of the sessions ended, `prune_device_tokens` (BAR-31 plan
//! S10): settings' `PruneDeviceTokens` each day at 03:30 in Bogotá, after `prune_ingest_runs`. A
//! token falls silent with its session at once, since a notification is sent to live sessions
//! alone; this job only takes its row away, within a day (BAR-97 spec §3.15).

use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_kernel::{AppError, Clock};
use barras_settings::application::PruneDeviceTokens;
use barras_settings::ports::DeviceTokenStore;
use time::macros::time;
use tokio_util::sync::CancellationToken;

/// Deletes the push tokens of the sessions no longer live at the time of its clock, each day at
/// 03:30 in Bogotá, with the standard retries and deadline. A run done twice deletes nothing the
/// second time.
pub struct PrunePushTokens {
    prune: PruneDeviceTokens,
}

impl PrunePushTokens {
    /// The job on the tokens of `tokens`, judged live at the time `clock` gives when it runs.
    pub fn new(tokens: Arc<dyn DeviceTokenStore>, clock: Arc<dyn Clock>) -> Self {
        Self {
            prune: PruneDeviceTokens { tokens, clock },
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

    /// One statement, which the shutdown does not cut short: it gets the runner's grace.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let deleted = self
            .prune
            .execute()
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        // A count alone: whose tokens they were stays out of the logs.
        tracing::info!(deleted, "the push tokens of ended sessions were deleted");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_adapter_postgres::DeviceTokenRepository;
    use barras_identity::domain::session::SessionLifetimes;
    use barras_kernel::SystemClock;

    use super::*;
    use crate::tests::closed_pools;

    #[tokio::test]
    async fn the_job_prunes_the_push_tokens_each_day_at_half_past_3_with_the_standard_retries_and_deadline()
     {
        let job = PrunePushTokens::new(
            Arc::new(DeviceTokenRepository::new(
                &closed_pools().await,
                SessionLifetimes::STANDARD,
            )),
            Arc::new(SystemClock),
        );

        assert_eq!(job.name(), "prune_device_tokens");
        assert_eq!(job.schedule(), Schedule::Daily(time!(03:30)));
        assert_eq!(job.retry_policy(), RetryPolicy::STANDARD);
        assert_eq!(job.deadline(), STANDARD_DEADLINE);
    }
}
