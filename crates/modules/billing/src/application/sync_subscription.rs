//! `SyncSubscription`: the app bought or restored, and asks for a reading now (BAR-53 spec §3.4).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use super::services::customer_reader::CustomerReader;
use super::services::time_left::TimeLeft;
use crate::domain::billing_switch::BillingSwitch;
use crate::domain::errors::BillingError;
use crate::domain::reading::Prompt;
use crate::domain::summary::{SubscriptionSummary, summary_of};
use crate::ports::{PlanEvents, SubscriptionStore, SyncLimit};

/// Reads the person at RevenueCat, tells their other phones when the plan changed, and answers the
/// subscription. Somebody who never asked for an id has bought nothing, and is not read.
pub struct SyncSubscription {
    pub switch: BillingSwitch,
    pub limit: Arc<dyn SyncLimit>,
    pub store: Arc<dyn SubscriptionStore>,
    pub reader: Arc<CustomerReader>,
    pub events: Arc<dyn PlanEvents>,
    pub clock: Arc<dyn Clock>,
}

impl SyncSubscription {
    pub async fn execute(&self, user: UserId) -> Result<SubscriptionSummary, BillingError> {
        self.switch.check()?;
        let time = TimeLeft::of_a_request(&*self.clock);
        self.limit.sync(user).await?;
        let Some(customer) = self.store.customer(user).await? else {
            return Ok(summary_of(None, self.clock.now()));
        };
        let read = self
            .reader
            .read(customer, Prompt::App, time.next()?)
            .await?;
        if read.plan_changed {
            self.events.plan_changed(user).await;
        }
        Ok(summary_of(read.reading.as_ref(), self.clock.now()))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use barras_kernel::{AppError, Plan};

    use super::*;
    use crate::domain::summary::Standing;
    use crate::testing::{Fakes, subscription};

    #[tokio::test]
    async fn a_purchase_is_read_at_once_and_told_once() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes.revenuecat.know(ana.id, vec![subscription("a")]);
        let sync = fakes.sync_subscription();

        let told = sync.execute(ana.user).await.unwrap();
        sync.execute(ana.user).await.unwrap();

        assert_eq!(told.plan.plan(), Plan::Pro);
        assert_eq!(told.standing, Standing::Active);
        assert_eq!(
            fakes.events.sent(),
            [ana.user],
            "the second changed nothing"
        );
        let within = Duration::from_millis(3_500);
        assert_eq!(fakes.revenuecat.asked(), [(ana.id, within); 2]);
    }

    #[tokio::test]
    async fn somebody_without_an_id_has_nothing_to_read() {
        let fakes = Fakes::default();

        let told = fakes.sync_subscription().execute(UserId::generate()).await;

        assert_eq!(told.unwrap().standing, Standing::None);
        assert_eq!(fakes.revenuecat.asked(), []);
    }

    #[tokio::test]
    async fn past_the_limit_nothing_is_read() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        let wait = Duration::from_secs(90);
        fakes.limit.refuse(wait);

        let error = fakes
            .sync_subscription()
            .execute(ana.user)
            .await
            .unwrap_err();

        assert_eq!(error.code(), "RATE_LIMITED");
        assert_eq!(error.retry_after(), Some(wait));
        assert_eq!(fakes.revenuecat.asked(), []);
    }

    #[tokio::test]
    async fn billing_off_is_unavailable_and_counts_no_reading() {
        let fakes = Fakes {
            switch: BillingSwitch::Off,
            ..Fakes::default()
        };
        let ana = fakes.customer(1);

        let error = fakes.sync_subscription().execute(ana.user).await;

        assert_eq!(error.unwrap_err().code(), "BILLING_UNAVAILABLE");
        assert_eq!(fakes.limit.counted(), 0);
        assert_eq!(fakes.revenuecat.asked(), []);
    }

    #[tokio::test]
    async fn any_port_down_is_unavailable_and_tells_nobody() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes.revenuecat.know(ana.id, vec![subscription("a")]);
        for outage in [
            &fakes.limit.outage,
            &fakes.database.outage,
            &fakes.revenuecat.outage,
        ] {
            outage.set(true);
            let failed = fakes.sync_subscription().execute(ana.user).await;
            outage.set(false);

            assert_eq!(failed.unwrap_err().code(), "BILLING_UNAVAILABLE");
        }
        assert_eq!(fakes.events.sent(), []);
    }
}
