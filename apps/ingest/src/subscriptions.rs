//! Billing's jobs (BAR-53 spec §3.4, §3.8; BAR-54 plan R8b, R11), on its use cases:
//! `renew_subscriptions`, each hour, which finds the changes whose notice was lost;
//! `remove_billing_customers`, each day, which has RevenueCat delete whoever deleted their account;
//! and `prune_billing_notices`, each day, which forgets the notices of 90 days ago. The first two
//! run only while RevenueCat is configured, and log counts alone: the id by which RevenueCat knows
//! a person is a credential.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_adapter_postgres::{NoticeRepository, Pools, RemovalRepository, SubscriptionRepository};
use barras_billing::application::{
    CustomerReader, PruneNotices, RemoveCustomers, RemoveCustomersInput, RenewSubscriptions,
    RenewSubscriptionsInput,
};
use barras_billing::domain::errors::BillingError;
use barras_billing::domain::reading::TestPurchases;
use barras_billing::ports::{CustomerRemover, SubscriptionSource};
use barras_bootstrap::with_sources;
use barras_kernel::{AppError, Clock};
use time::macros::time;
use tokio_util::sync::CancellationToken;

/// The time between two requests of the jobs, which share a client: 4 a second, half of the 480 a
/// minute that RevenueCat allows, which leaves the rest to the requests of `barras-api`.
pub const PACE: Duration = Duration::from_millis(250);

const HOUR: Duration = Duration::from_secs(60 * 60);

/// The code of a renewal that could not read some of those due.
const RENEWAL_FAILED: &str = "SUBSCRIPTION_RENEWAL_FAILED";
/// The code of a removal that could not delete some of those gone.
const REMOVAL_FAILED: &str = "BILLING_REMOVAL_FAILED";

/// Reads again everybody whose time has come. Whoever could not be read waits an hour, and the run
/// fails, which is what says so in the runs' record and metrics: its retry finds them put off and
/// reads only those left.
pub struct RenewSubscriptionsJob {
    renew: RenewSubscriptions,
}

impl RenewSubscriptionsJob {
    pub fn new(
        pools: &Pools,
        source: Arc<dyn SubscriptionSource>,
        test_purchases: TestPurchases,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let store = Arc::new(SubscriptionRepository::for_a_job(pools));
        Self {
            renew: RenewSubscriptions {
                store: store.clone(),
                reader: CustomerReader {
                    store,
                    source,
                    test_purchases,
                    clock: clock.clone(),
                },
                clock,
            },
        }
    }
}

#[async_trait]
impl Job for RenewSubscriptionsJob {
    fn name(&self) -> &'static str {
        "renew_subscriptions"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Every(HOUR)
    }

    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        let stopped = || cancel.is_cancelled();
        let input = RenewSubscriptionsInput { stopped: &stopped };
        let report = self.renew.execute(input).await.map_err(job_error)?;
        tracing::info!(
            read = report.read,
            changed = report.changed,
            "the subscriptions due were read again"
        );
        if report.out_of_time {
            tracing::warn!("the time of the run ended with people still due to be read again");
        }
        warn_each(&report.failures, "a subscription could not be read again");
        failed_if(report.failed > 0, RENEWAL_FAILED)
    }
}

/// Asks RevenueCat to delete each customer whose account the purge deleted, and forgets the id of
/// each one it no longer knows.
pub struct RemoveBillingCustomers {
    remove: RemoveCustomers,
}

impl RemoveBillingCustomers {
    pub fn new(pools: &Pools, remover: Arc<dyn CustomerRemover>, clock: Arc<dyn Clock>) -> Self {
        Self {
            remove: RemoveCustomers {
                removals: Arc::new(RemovalRepository::new(pools)),
                remover,
                clock,
            },
        }
    }
}

#[async_trait]
impl Job for RemoveBillingCustomers {
    fn name(&self) -> &'static str {
        "remove_billing_customers"
    }

    /// At night, so that it shares RevenueCat's limit with few requests of `barras-api`.
    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(04:30))
    }

    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        let stopped = || cancel.is_cancelled();
        let input = RemoveCustomersInput { stopped: &stopped };
        let report = self.remove.execute(input).await.map_err(job_error)?;
        tracing::info!(
            asked = report.asked,
            gone = report.gone,
            "RevenueCat was asked to delete the customers of accounts deleted"
        );
        warn_each(&report.failures, "a customer could not be removed");
        failed_if(report.failed > 0, REMOVAL_FAILED)
    }
}

/// Deletes the notices handled more than 90 days ago. It asks RevenueCat nothing, so it runs while
/// billing is off too: a deployment that stops selling still forgets.
pub struct PruneBillingNotices {
    prune: PruneNotices,
}

impl PruneBillingNotices {
    pub fn new(pools: &Pools, clock: Arc<dyn Clock>) -> Self {
        Self {
            prune: PruneNotices {
                notices: Arc::new(NoticeRepository::new(pools)),
                clock,
            },
        }
    }
}

#[async_trait]
impl Job for PruneBillingNotices {
    fn name(&self) -> &'static str {
        "prune_billing_notices"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(03:45))
    }

    /// One statement, which the shutdown does not cut short: it gets the runner's grace.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let deleted = self.prune.execute().await.map_err(job_error)?;
        tracing::info!(deleted, "the old notices of RevenueCat were deleted");
        Ok(())
    }
}

fn job_error(error: BillingError) -> JobError {
    JobError::with_source(error.code(), error)
}

fn failed_if(failed: bool, code: &'static str) -> Result<(), JobError> {
    if failed {
        return Err(JobError::new(code));
    }
    Ok(())
}

/// One line for each failure kept, without saying whose.
fn warn_each(failures: &[BillingError], message: &'static str) {
    for failure in failures {
        tracing::warn!(code = failure.code(), error = %with_sources(failure), "{message}");
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_billing::testing::Fakes;
    use barras_kernel::SystemClock;

    use super::*;
    use crate::tests::closed_pools;

    #[tokio::test]
    async fn each_job_has_its_time_and_the_standard_retries_and_deadline() {
        let pools = closed_pools().await;
        let revenuecat = Fakes::default().revenuecat;
        let clock = Arc::new(SystemClock);
        let jobs: [Arc<dyn Job>; 3] = [
            Arc::new(RenewSubscriptionsJob::new(
                &pools,
                revenuecat.clone(),
                TestPurchases::Drop,
                clock.clone(),
            )),
            Arc::new(RemoveBillingCustomers::new(
                &pools,
                revenuecat,
                clock.clone(),
            )),
            Arc::new(PruneBillingNotices::new(&pools, clock)),
        ];

        let named = jobs.each_ref().map(|job| (job.name(), job.schedule()));

        assert_eq!(
            named,
            [
                ("renew_subscriptions", Schedule::Every(HOUR)),
                ("remove_billing_customers", Schedule::Daily(time!(04:30))),
                ("prune_billing_notices", Schedule::Daily(time!(03:45))),
            ]
        );
        for job in &jobs {
            assert_eq!(job.retry_policy(), RetryPolicy::STANDARD, "{}", job.name());
            assert_eq!(job.deadline(), STANDARD_DEADLINE, "{}", job.name());
        }
    }
}
