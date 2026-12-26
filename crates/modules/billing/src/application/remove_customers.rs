//! `RemoveCustomers`: the daily job that deletes at RevenueCat whoever deleted their account
//! (BAR-53 spec §3.8).

use std::sync::Arc;

use barras_kernel::Clock;

use super::services::job_run::{JOB_ANSWER, JobRun, PAGE, keep_failure};
use crate::domain::customer::CustomerId;
use crate::domain::errors::BillingError;
use crate::ports::{CustomerRemover, Removal, RemovalStore};

pub struct RemoveCustomersInput<'a> {
    /// Whether the job was told to stop, asked before each customer.
    pub stopped: &'a (dyn Fn() -> bool + Sync),
}

/// How the run went.
#[derive(Debug, Default)]
pub struct RemovalReport {
    /// Those RevenueCat has taken the deletion of, who stay until it no longer knows them.
    pub asked: usize,
    /// Those it does not know, now forgotten here.
    pub gone: usize,
    pub failed: usize,
    /// The errors of the first 10 counted in `failed`, for the job to log with their sources.
    pub failures: Vec<BillingError>,
}

/// Asks RevenueCat to delete each customer, and forgets the random id of each one it no longer
/// knows. It takes a deletion and does it later, so its word that it will is no proof: the id stays,
/// and the next run asks again until there is nobody to delete. One that fails is counted and stays
/// too (BAR-54 plan R11).
pub struct RemoveCustomers {
    pub removals: Arc<dyn RemovalStore>,
    pub remover: Arc<dyn CustomerRemover>,
    pub clock: Arc<dyn Clock>,
}

impl RemoveCustomers {
    pub async fn execute(
        &self,
        input: RemoveCustomersInput<'_>,
    ) -> Result<RemovalReport, BillingError> {
        let run = JobRun::start(&*self.clock, input.stopped);
        let mut report = RemovalReport::default();
        let mut after = None;
        while run.goes_on() {
            let page = self.removals.pending(after, PAGE).await?;
            for customer in &page {
                if !run.goes_on() {
                    return Ok(report);
                }
                match self.remove_one(*customer).await {
                    Ok(Removal::Asked) => report.asked += 1,
                    Ok(Removal::Gone) => report.gone += 1,
                    Err(failure) => {
                        report.failed += 1;
                        keep_failure(&mut report.failures, failure);
                    }
                }
            }
            after = page.last().copied();
            if page.len() < usize::from(PAGE) {
                break;
            }
        }
        Ok(report)
    }

    async fn remove_one(&self, customer: CustomerId) -> Result<Removal, BillingError> {
        let removal = self.remover.remove(customer, JOB_ANSWER).await?;
        if removal == Removal::Gone {
            self.removals.forget(customer).await?;
        }
        Ok(removal)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::testing::{Fakes, customer_id};

    async fn run(fakes: &Fakes) -> RemovalReport {
        let input = RemoveCustomersInput { stopped: &|| false };
        fakes.remove_customers().execute(input).await.unwrap()
    }

    #[tokio::test]
    async fn whoever_deleted_their_account_is_forgotten_once_revenuecat_no_longer_knows_them() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes.database.delete(ana.user);

        let report = run(&fakes).await;

        assert_eq!((report.asked, report.gone, report.failed), (1, 0, 0));
        assert_eq!(fakes.revenuecat.removed(), [ana.id]);
        assert_eq!(fakes.database.removals(), [ana.id], "only taken, so far");

        let report = run(&fakes).await;

        assert_eq!((report.asked, report.gone, report.failed), (0, 1, 0));
        assert_eq!(fakes.database.removals(), []);
    }

    #[tokio::test]
    async fn every_page_is_tried_once_and_one_that_fails_waits_for_the_next_run() {
        let fakes = Fakes::default();
        for byte in 1..=120 {
            let customer = fakes.customer(byte);
            fakes.database.delete(customer.user);
        }
        // The last of the first page among them.
        for byte in 45..=56 {
            fakes.revenuecat.fail(customer_id(byte));
        }

        let report = run(&fakes).await;

        assert_eq!((report.asked, report.gone, report.failed), (108, 0, 12));
        assert_eq!(report.failures.len(), 10);
        let report = run(&fakes).await;
        assert_eq!((report.asked, report.gone, report.failed), (0, 108, 12));
        assert_eq!(fakes.database.removals().len(), 12);
    }

    #[tokio::test]
    async fn a_run_told_to_stop_or_out_of_time_starts_nobody_else() {
        let fakes = Fakes::default();
        for byte in 1..=3 {
            let customer = fakes.customer(byte);
            fakes.database.delete(customer.user);
        }
        let stopped = RemoveCustomersInput { stopped: &|| true };
        let report = fakes.remove_customers().execute(stopped).await.unwrap();
        assert_eq!(report.asked, 0);

        // Asked once for the page and once for each customer: at the third, 8 minutes have passed.
        let slow = || {
            fakes.clock.advance(time::Duration::minutes(2));
            false
        };
        let input = RemoveCustomersInput { stopped: &slow };
        let report = fakes.remove_customers().execute(input).await.unwrap();
        assert_eq!(report.asked, 2);
    }

    #[tokio::test]
    async fn a_page_that_cannot_be_read_fails_the_run() {
        let fakes = Fakes::default();
        fakes.database.outage.set(true);

        let input = RemoveCustomersInput { stopped: &|| false };
        let failed = fakes.remove_customers().execute(input).await;

        assert_eq!(failed.unwrap_err().code(), "BILLING_UNAVAILABLE");
    }
}
