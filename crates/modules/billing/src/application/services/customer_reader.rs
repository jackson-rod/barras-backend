//! `CustomerReader`: one reading of a person at RevenueCat, kept.

use std::sync::Arc;
use std::time::Duration;

use barras_kernel::Clock;

use crate::domain::customer::Customer;
use crate::domain::errors::BillingError;
use crate::domain::plan::plan_of;
use crate::domain::reading::{NewReading, Prompt, Reading, TestPurchases};
use crate::ports::{Kept, SubscriptionSource, SubscriptionStore};

/// Reads a person's subscriptions again and keeps what RevenueCat says, for a notice, for the app
/// and for the hourly job alike.
pub struct CustomerReader {
    pub store: Arc<dyn SubscriptionStore>,
    pub source: Arc<dyn SubscriptionSource>,
    pub test_purchases: TestPurchases,
    pub clock: Arc<dyn Clock>,
}

/// What is held of the person once the reading is kept.
pub(crate) struct Read {
    pub(crate) reading: Option<Reading>,
    /// Whether this reading changed their plan or its end, so that the app must be told.
    pub(crate) plan_changed: bool,
}

impl CustomerReader {
    pub(crate) async fn read(
        &self,
        customer: Customer,
        prompt: Prompt,
        within: Duration,
    ) -> Result<Read, BillingError> {
        // Taken before RevenueCat is asked: its answer may be as old as the question.
        let started_at = self.clock.now();
        let answer = self.source.read(customer.id, within).await?;
        let new = NewReading {
            started_at,
            prompt,
            answer: answer.counting(self.test_purchases),
        };
        match self.store.keep(customer, new).await? {
            Kept::Replaced { before, after } => {
                let now = self.clock.now();
                Ok(Read {
                    plan_changed: plan_of(before.as_ref(), now) != plan_of(Some(&after), now),
                    reading: Some(after),
                })
            }
            Kept::Later(held) => Ok(Read {
                reading: Some(held),
                plan_changed: false,
            }),
            Kept::Gone => Ok(Read {
                reading: None,
                plan_changed: false,
            }),
            Kept::Refused => Err(BillingError::Unavailable(
                "RevenueCat does not know a customer whose access we hold".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::domain::reading::CustomerAnswer;
    use crate::domain::subscription::{PurchaseEnvironment, Subscription};
    use crate::testing::{Fakes, subscription};

    const WITHIN: Duration = Duration::from_secs(1);

    #[tokio::test]
    async fn the_first_reading_is_kept_from_when_it_started_and_changes_the_plan() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes.revenuecat.know(ana.id, vec![subscription("a")]);
        fakes.revenuecat.take(time::Duration::seconds(1));
        let asked_at = fakes.clock.now();

        let read = fakes.reader().read(ana, Prompt::App, WITHIN).await.unwrap();

        let held = fakes.database.held(ana.user).unwrap();
        assert_eq!(held.started_at, asked_at);
        assert_eq!(held.subscriptions, [subscription("a")]);
        assert_eq!(read.reading, Some(held));
        assert!(read.plan_changed);
        assert_eq!(fakes.revenuecat.asked(), [(ana.id, WITHIN)]);
    }

    #[tokio::test]
    async fn the_same_answer_again_changes_no_plan() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes.revenuecat.know(ana.id, vec![subscription("a")]);
        fakes.reader().read(ana, Prompt::App, WITHIN).await.unwrap();
        fakes.clock.advance(time::Duration::minutes(1));

        let again = fakes.reader().read(ana, Prompt::App, WITHIN).await.unwrap();

        assert!(!again.plan_changed);
        assert_eq!(again.reading.unwrap().started_at, fakes.clock.now());
    }

    #[tokio::test]
    async fn a_new_end_changes_the_plan_and_so_does_a_refund() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        let paid = subscription("a");
        fakes.revenuecat.know(ana.id, vec![paid.clone()]);
        fakes.reader().read(ana, Prompt::App, WITHIN).await.unwrap();

        let cancelled = Subscription {
            renews: false,
            ..paid
        };
        let refunded = Subscription {
            gives_access: false,
            ..cancelled.clone()
        };
        for changed in [cancelled, refunded] {
            fakes.revenuecat.know(ana.id, vec![changed]);
            assert!(
                fakes
                    .reader()
                    .read(ana, Prompt::App, WITHIN)
                    .await
                    .unwrap()
                    .plan_changed
            );
        }
    }

    // Its answer comes after that of a reading that started later.
    #[tokio::test]
    async fn a_reading_overtaken_by_a_later_one_answers_the_later_and_tells_of_no_change() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes.revenuecat.know(ana.id, vec![]);
        let later = fakes.hold(ana, vec![subscription("a")]);
        fakes.clock.advance(time::Duration::seconds(-1));

        let read = fakes.reader().read(ana, Prompt::App, WITHIN).await.unwrap();

        assert_eq!(read.reading, Some(later.clone()));
        assert!(!read.plan_changed);
        assert_eq!(fakes.database.held(ana.user), Some(later));
    }

    #[tokio::test]
    async fn a_customer_revenuecat_does_not_know_keeps_the_access_we_hold_and_fails() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        let held = fakes.hold(ana, vec![subscription("a")]);
        fakes.clock.advance(time::Duration::hours(1));

        let refused = fakes.reader().read(ana, Prompt::App, WITHIN).await;

        assert_eq!(refused.err().unwrap().code(), "BILLING_UNAVAILABLE");
        assert_eq!(fakes.database.held(ana.user), Some(held));
    }

    #[tokio::test]
    async fn a_customer_it_does_not_know_without_access_is_read_as_having_nothing() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);

        let read = fakes.reader().read(ana, Prompt::App, WITHIN).await.unwrap();

        assert_eq!(read.reading.unwrap().subscriptions, []);
        assert!(!read.plan_changed);
    }

    #[tokio::test]
    async fn a_test_purchase_is_stored_only_where_it_counts() {
        let bought = Subscription {
            environment: PurchaseEnvironment::Test,
            ..subscription("a")
        };
        for (test_purchases, stored) in [(TestPurchases::Count, 1), (TestPurchases::Drop, 0)] {
            let fakes = Fakes {
                test_purchases,
                ..Fakes::default()
            };
            let ana = fakes.customer(1);
            fakes.revenuecat.know(ana.id, vec![bought.clone()]);

            let read = fakes.reader().read(ana, Prompt::App, WITHIN).await.unwrap();

            assert_eq!(read.reading.unwrap().subscriptions.len(), stored);
            assert_eq!(read.plan_changed, stored == 1);
        }
    }

    #[tokio::test]
    async fn a_person_deleted_meanwhile_is_no_failure() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes.database.delete(ana.user);

        let read = fakes.reader().read(ana, Prompt::App, WITHIN).await.unwrap();

        assert_eq!(read.reading, None);
        assert!(!read.plan_changed);
    }

    #[tokio::test]
    async fn revenuecat_or_the_store_down_changes_nothing() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes
            .revenuecat
            .answer(ana.id, CustomerAnswer::Known(vec![subscription("a")]));
        for outage in [&fakes.revenuecat.outage, &fakes.database.outage] {
            outage.set(true);
            let failed = fakes.reader().read(ana, Prompt::App, WITHIN).await;
            outage.set(false);

            assert_eq!(failed.err().unwrap().code(), "BILLING_UNAVAILABLE");
            assert_eq!(fakes.database.held(ana.user), None);
        }
    }
}
