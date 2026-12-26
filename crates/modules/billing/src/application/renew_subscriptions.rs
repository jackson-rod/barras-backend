//! `RenewSubscriptions`: the hourly job, which finds the changes whose notice was lost (BAR-53
//! spec §3.4).

use std::sync::Arc;

use barras_kernel::Clock;

use super::services::customer_reader::CustomerReader;
use super::services::job_run::{JOB_ANSWER, JobRun, PAGE, keep_failure};
use crate::domain::errors::BillingError;
use crate::ports::{DueCustomer, SubscriptionStore};

pub struct RenewSubscriptionsInput<'a> {
    /// Whether the job was told to stop, asked before each customer.
    pub stopped: &'a (dyn Fn() -> bool + Sync),
}

/// How the run went. `changed` counts those of `read` whose plan or its end changed.
#[derive(Debug, Default)]
pub struct RenewalReport {
    pub read: usize,
    pub changed: usize,
    pub failed: usize,
    /// The errors of the first 10 counted in `failed`, for the job to log with their sources.
    pub failures: Vec<BillingError>,
}

/// Reads again everybody whose time to be read has come, as `next_read` set it. One that fails is
/// counted, stays due for the next run, and the next one goes on; the run fails only when a page
/// cannot be read. It sends no event: `barras-ingest` may not write to a person's channel, and the
/// next refresh brings the plan (BAR-53 spec §3.6).
pub struct RenewSubscriptions {
    pub store: Arc<dyn SubscriptionStore>,
    pub reader: CustomerReader,
    pub clock: Arc<dyn Clock>,
}

impl RenewSubscriptions {
    pub async fn execute(
        &self,
        input: RenewSubscriptionsInput<'_>,
    ) -> Result<RenewalReport, BillingError> {
        let run = JobRun::start(&*self.clock, input.stopped);
        let due_by = self.clock.now();
        let mut report = RenewalReport::default();
        let mut after = None;
        while run.goes_on() {
            let page = self.store.due(due_by, after, PAGE).await?;
            for due in &page {
                if !run.goes_on() {
                    return Ok(report);
                }
                self.read_one(due, &mut report).await;
            }
            after = page.last().map(|due| (due.next_read_at, due.customer.user));
            if page.len() < usize::from(PAGE) {
                break;
            }
        }
        Ok(report)
    }

    async fn read_one(&self, due: &DueCustomer, report: &mut RenewalReport) {
        match self.reader.read(due.customer, JOB_ANSWER).await {
            Ok(read) => {
                report.read += 1;
                report.changed += usize::from(read.plan_changed);
            }
            Err(failure) => {
                report.failed += 1;
                keep_failure(&mut report.failures, failure);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::Duration;

    use super::*;
    use crate::domain::customer::Customer;
    use crate::testing::{Fakes, subscription};

    async fn run(fakes: &Fakes) -> RenewalReport {
        let input = RenewSubscriptionsInput { stopped: &|| false };
        fakes.renew_subscriptions().execute(input).await.unwrap()
    }

    /// `count` customers whose subscription has ended by the clock, all still renewing.
    fn all_due(fakes: &Fakes, count: u8) -> Vec<Customer> {
        let people: Vec<_> = (1..=count).map(|byte| fakes.customer(byte)).collect();
        for customer in &people {
            fakes.hold(*customer, vec![subscription("a")]);
            fakes.revenuecat.know(customer.id, vec![subscription("a")]);
        }
        let end = subscription("a").ends_at.unwrap();
        fakes.clock.set(end);
        people
    }

    #[tokio::test]
    async fn a_renewal_whose_notice_was_lost_is_found_at_the_end_and_nobody_is_told() {
        let fakes = Fakes::default();
        let ana = all_due(&fakes, 1)[0];
        let mut renewed = subscription("a");
        renewed.ends_at = renewed.ends_at.map(|end| end + Duration::days(30));
        fakes.revenuecat.know(ana.id, vec![renewed.clone()]);

        let report = run(&fakes).await;

        assert_eq!((report.read, report.changed, report.failed), (1, 1, 0));
        assert_eq!(
            fakes.database.held(ana.user).unwrap().subscriptions,
            [renewed]
        );
        assert_eq!(fakes.events.sent(), []);
        assert_eq!(
            fakes.revenuecat.asked(),
            [(ana.id, std::time::Duration::from_secs(20))]
        );
        assert_eq!(run(&fakes).await.read, 0, "read already");
    }

    #[tokio::test]
    async fn nobody_is_read_before_their_time() {
        let fakes = Fakes::default();
        all_due(&fakes, 1);
        fakes.clock.advance(Duration::nanoseconds(-1));

        assert_eq!(run(&fakes).await.read, 0);
    }

    // Two pages and a part of a third, each read once though those that fail stay due, the last of
    // the first page among them.
    #[tokio::test]
    async fn every_page_is_read_once_and_one_that_fails_stays_due() {
        let fakes = Fakes::default();
        let people = all_due(&fakes, 120);
        for customer in &people[44..56] {
            fakes.revenuecat.fail(customer.id);
        }

        let report = run(&fakes).await;

        assert_eq!((report.read, report.changed, report.failed), (108, 0, 12));
        assert_eq!(report.failures.len(), 10);
        assert_eq!(fakes.revenuecat.asked().len(), 120);
        assert_eq!(run(&fakes).await.failed, 12, "the next run tries again");
    }

    #[tokio::test]
    async fn a_run_told_to_stop_or_out_of_time_starts_nobody_else() {
        let fakes = Fakes::default();
        all_due(&fakes, 3);
        let stopped = RenewSubscriptionsInput { stopped: &|| true };
        let report = fakes.renew_subscriptions().execute(stopped).await.unwrap();
        assert_eq!(report.read, 0);

        // Asked once for the page and once for each customer: at the third, 8 minutes have passed.
        let slow = || {
            fakes.clock.advance(Duration::minutes(2));
            false
        };
        let input = RenewSubscriptionsInput { stopped: &slow };
        let report = fakes.renew_subscriptions().execute(input).await.unwrap();
        assert_eq!(report.read, 2);
    }

    #[tokio::test]
    async fn a_page_that_cannot_be_read_fails_the_run() {
        let fakes = Fakes::default();
        fakes.database.outage.set(true);

        let input = RenewSubscriptionsInput { stopped: &|| false };
        let failed = fakes.renew_subscriptions().execute(input).await;

        assert_eq!(failed.unwrap_err().code(), "BILLING_UNAVAILABLE");
    }
}
