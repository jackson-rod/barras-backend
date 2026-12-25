//! The job that erases the drafts no one confirmed, `expire_drafts` (BAR-49 plan R7): capital's
//! `ExpireDrafts` each day at 04:00 in Bogotá, after the jobs that prune. What was read of a
//! receipt says where its person was and what they bought, so 30 days after it was read nothing of
//! it stays but its fingerprint (BAR-43 spec §3.9).

use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_capital::application::ExpireDrafts as Expire;
use barras_capital::ports::DraftStore;
use barras_kernel::{AppError, Clock};
use time::macros::time;
use tokio_util::sync::CancellationToken;

/// Erases what every draft that has waited over 30 days at the time of its clock holds, each day at
/// 04:00 in Bogotá, with the standard retries and deadline. A run done twice erases nothing the
/// second time.
pub struct ExpireDrafts {
    expire: Expire,
}

impl ExpireDrafts {
    /// The job on the drafts of `drafts`, at the time `clock` gives when it runs.
    pub fn new(drafts: Arc<dyn DraftStore>, clock: Arc<dyn Clock>) -> Self {
        Self {
            expire: Expire { drafts, clock },
        }
    }
}

#[async_trait]
impl Job for ExpireDrafts {
    fn name(&self) -> &'static str {
        "expire_drafts"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(04:00))
    }

    /// One statement for each batch, each kept whatever becomes of the next: a run the shutdown or
    /// the deadline stops leaves the rest to the one after it.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let expired = self
            .expire
            .execute()
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        // A count alone: whose drafts they were, and of what, stays out of the logs.
        tracing::info!(expired, "the drafts no one confirmed were erased");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_adapter_postgres::CapitalDraftRepository;
    use barras_kernel::SystemClock;

    use super::*;
    use crate::tests::closed_pools;

    #[tokio::test]
    async fn the_job_erases_the_drafts_each_day_at_4_with_the_standard_retries_and_deadline() {
        let job = ExpireDrafts::new(
            Arc::new(CapitalDraftRepository::new(&closed_pools().await)),
            Arc::new(SystemClock),
        );

        assert_eq!(job.name(), "expire_drafts");
        assert_eq!(job.schedule(), Schedule::Daily(time!(04:00)));
        assert_eq!(job.retry_policy(), RetryPolicy::STANDARD);
        assert_eq!(job.deadline(), STANDARD_DEADLINE);
    }
}
