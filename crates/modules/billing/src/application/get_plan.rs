//! `GetPlan`: the plan a person is on, for the access token (BAR-53 spec §3.1).

use std::sync::Arc;

use barras_kernel::{Clock, Entitlements, UserId};

use crate::domain::errors::BillingError;
use crate::domain::plan::plan_of;
use crate::ports::SubscriptionStore;

/// Reads what is held, and never RevenueCat: signing in must not wait for it. It answers with
/// billing off too, from what is held.
pub struct GetPlan {
    pub store: Arc<dyn SubscriptionStore>,
    pub clock: Arc<dyn Clock>,
}

impl GetPlan {
    pub async fn execute(&self, user: UserId) -> Result<Entitlements, BillingError> {
        let reading = self.store.reading(user).await?;
        Ok(plan_of(reading.as_ref(), self.clock.now()))
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Plan};
    use time::Duration;

    use super::*;
    use crate::testing::{Fakes, subscription};

    #[tokio::test]
    async fn a_person_is_on_lite_until_a_reading_gives_them_pro_and_after_its_end() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        assert_eq!(
            fakes.get_plan().execute(ana.user).await.unwrap(),
            Entitlements::lite()
        );

        fakes.hold(ana, vec![subscription("a")]);
        let pro = fakes.get_plan().execute(ana.user).await.unwrap();
        assert_eq!(pro.plan(), Plan::Pro);

        fakes.clock.advance(Duration::days(400));
        assert_eq!(
            fakes.get_plan().execute(ana.user).await.unwrap(),
            Entitlements::lite()
        );
        assert_eq!(fakes.revenuecat.asked(), []);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.database.outage.set(true);

        let error = fakes.get_plan().execute(UserId::generate()).await;

        assert_eq!(error.unwrap_err().code(), "BILLING_UNAVAILABLE");
    }
}
