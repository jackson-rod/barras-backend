//! `GetSubscription`: what a person is told of their subscription (BAR-53 spec §3.17).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::BillingError;
use crate::domain::summary::{SubscriptionSummary, summary_of};
use crate::ports::SubscriptionStore;

/// Reads what is held, so that it answers with billing off too (BAR-54 plan R12).
pub struct GetSubscription {
    pub store: Arc<dyn SubscriptionStore>,
    pub clock: Arc<dyn Clock>,
}

impl GetSubscription {
    pub async fn execute(&self, user: UserId) -> Result<SubscriptionSummary, BillingError> {
        let reading = self.store.reading(user).await?;
        Ok(summary_of(reading.as_ref(), self.clock.now()))
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Plan};

    use super::*;
    use crate::domain::billing_switch::BillingSwitch;
    use crate::domain::summary::Standing;
    use crate::testing::{Fakes, subscription};

    #[tokio::test]
    async fn it_tells_what_the_last_reading_said() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes.hold(ana, vec![subscription("a")]);

        let told = fakes.get_subscription().execute(ana.user).await.unwrap();

        assert_eq!(told.standing, Standing::Active);
        assert_eq!(told.plan.plan(), Plan::Pro);
    }

    #[tokio::test]
    async fn with_billing_off_a_person_without_a_subscription_is_on_lite() {
        let fakes = Fakes {
            switch: BillingSwitch::Off,
            ..Fakes::default()
        };

        let told = fakes.get_subscription().execute(UserId::generate()).await;

        let told = told.unwrap();
        assert_eq!(told.standing, Standing::None);
        assert_eq!(told.plan.plan(), Plan::Lite);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.database.outage.set(true);

        let error = fakes.get_subscription().execute(UserId::generate()).await;

        assert_eq!(error.unwrap_err().code(), "BILLING_UNAVAILABLE");
    }
}
