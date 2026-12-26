//! `RenewSubscriptions`: the hourly job, which finds the changes whose notice was lost (BAR-53
//! spec §3.4).

use std::sync::Arc;

use barras_kernel::Clock;
use time::Duration;

use super::services::customer_reader::CustomerReader;
use super::services::job_run::{JOB_ANSWER, JobRun, PAGE, keep_failure};
use crate::domain::errors::BillingError;
use crate::domain::reading::Prompt;
use crate::ports::{DueCustomer, SubscriptionStore};

pub struct RenewSubscriptionsInput<'a> {
    /// Whether the job was told to stop, asked before each customer.
    pub stopped: &'a (dyn Fn() -> bool + Sync),
}

/// How long one who could not be read waits for the next try.
const AFTER_A_FAILURE: Duration = Duration::hours(1);

/// How the run went. `changed` counts those of `read` whose plan or its end changed.
#[derive(Debug, Default)]
pub struct RenewalReport {
    pub read: usize,
    pub changed: usize,
    pub failed: usize,
    /// Whether the run's time was over with people still due, whom the next run reads.
    pub out_of_time: bool,
    /// The first 10 errors, for the job to log with their sources.
    pub failures: Vec<BillingError>,
}

/// Reads again everybody whose time to be read has come, as `next_read` set it. One that fails is
/// counted and put off for an hour, so that those who always fail do not fill every run, and the
/// next one goes on; the run fails only when a page cannot be read. It sends no event: `barras-ingest` may not write to a person's channel, and the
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
        // The page is asked for though the time may be over: only it says whether somebody is left.
        loop {
            let page = self.store.due(due_by, after, PAGE).await?;
            for due in &page {
                if !run.goes_on() {
                    report.out_of_time = run.is_out_of_time();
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
        match self
            .reader
            .read(due.customer, Prompt::Job, JOB_ANSWER)
            .await
        {
            Ok(read) => {
                report.read += 1;
                report.changed += usize::from(read.plan_changed);
            }
            Err(failure) => {
                report.failed += 1;
                keep_failure(&mut report.failures, failure);
                let again_at = self.clock.now() + AFTER_A_FAILURE;
                if let Err(failure) = self.store.postpone(*due, again_at).await {
                    keep_failure(&mut report.failures, failure);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::domain::customer::Customer;
    use crate::testing::{Fakes, at_hour, subscription};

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
        let a_week_in = at_hour(7 * 24);
        fakes.clock.set(a_week_in - Duration::nanoseconds(1));

        assert_eq!(run(&fakes).await.read, 0);
    }

    // Two pages and a part of a third, each read once though some fail, the last of
    // the first page among them.
    #[tokio::test]
    async fn every_page_is_read_once_and_one_that_fails_waits_an_hour() {
        let fakes = Fakes::default();
        let people = all_due(&fakes, 120);
        for customer in &people[44..56] {
            fakes.revenuecat.fail(customer.id);
        }

        let report = run(&fakes).await;

        assert_eq!((report.read, report.changed, report.failed), (108, 0, 12));
        assert_eq!(report.failures.len(), 10);
        assert_eq!(fakes.revenuecat.asked().len(), 120);
        assert_eq!(run(&fakes).await.failed, 0, "not before an hour");
        fakes.clock.advance(Duration::hours(1));
        assert_eq!(run(&fakes).await.failed, 12, "then they are tried again");
    }

    #[tokio::test]
    async fn a_run_told_to_stop_or_out_of_time_starts_nobody_else_and_only_the_second_says_so() {
        let fakes = Fakes::default();
        all_due(&fakes, 5);
        let stopped = RenewSubscriptionsInput { stopped: &|| true };
        let report = fakes.renew_subscriptions().execute(stopped).await.unwrap();
        assert_eq!((report.read, report.out_of_time), (0, false));

        // Asked once for each customer: at the fourth, 8 minutes have passed.
        let slow = || {
            fakes.clock.advance(Duration::minutes(2));
            false
        };
        let input = RenewSubscriptionsInput { stopped: &slow };
        let report = fakes.renew_subscriptions().execute(input).await.unwrap();
        assert_eq!((report.read, report.out_of_time), (3, true));
    }

    #[tokio::test]
    async fn a_run_whose_last_reading_ends_its_time_leaves_nobody_due() {
        for (people, out_of_time) in [(50, false), (51, true)] {
            let fakes = Fakes::default();
            all_due(&fakes, people);
            fakes.revenuecat.take(Duration::milliseconds(9_600));

            let report = run(&fakes).await;

            assert_eq!((report.read, report.out_of_time), (50, out_of_time));
        }
    }

    // A notice settled one while the job was failing to read them.
    #[tokio::test]
    async fn one_settled_meanwhile_is_not_put_off() {
        let fakes = Fakes::default();
        let ana = all_due(&fakes, 1)[0];
        let now = fakes.clock.now();
        let due = fakes.database.due(now, None, 1).await.unwrap()[0];
        fakes.clock.advance(Duration::days(-20));
        fakes.hold(ana, vec![subscription("a")]);
        fakes.clock.set(now);

        let in_an_hour = now + Duration::hours(1);
        fakes.database.postpone(due, in_an_hour).await.unwrap();

        assert_eq!(run(&fakes).await.read, 1);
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
