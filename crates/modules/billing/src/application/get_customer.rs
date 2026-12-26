//! `GetCustomer`: the id by which RevenueCat knows a person (BAR-53 spec §3.3).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::billing_switch::BillingSwitch;
use crate::domain::customer::CustomerId;
use crate::domain::errors::BillingError;
use crate::ports::{CustomerIds, SubscriptionStore};

/// Answers the person's id, and makes it the first time.
pub struct GetCustomer {
    pub switch: BillingSwitch,
    pub store: Arc<dyn SubscriptionStore>,
    pub ids: Arc<dyn CustomerIds>,
    pub clock: Arc<dyn Clock>,
}

impl GetCustomer {
    pub async fn execute(&self, user: UserId) -> Result<CustomerId, BillingError> {
        self.switch.check()?;
        if let Some(customer) = self.store.customer(user).await? {
            return Ok(customer.id);
        }
        let drawn = self.ids.draw()?;
        self.store
            .keep_customer(user, drawn, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn the_id_is_made_once_and_is_each_persons_own() {
        let fakes = Fakes::default();
        let (ana, bob) = (UserId::generate(), UserId::generate());
        let get_customer = fakes.get_customer();

        let first = get_customer.execute(ana).await.unwrap();
        let again = get_customer.execute(ana).await.unwrap();
        let other = get_customer.execute(bob).await.unwrap();

        assert_eq!(first, again);
        assert_ne!(first, other);
        assert_eq!(first.expose().get_version_num(), 4);
    }

    #[tokio::test]
    async fn billing_off_answers_unavailable_even_to_somebody_who_has_an_id() {
        let fakes = Fakes {
            switch: BillingSwitch::Off,
            ..Fakes::default()
        };
        let ana = fakes.customer(1);

        let error = fakes.get_customer().execute(ana.user).await.unwrap_err();

        assert_eq!(error.code(), "BILLING_UNAVAILABLE");
    }

    #[tokio::test]
    async fn the_store_or_the_random_source_down_is_unavailable() {
        let fakes = Fakes::default();
        for outage in [&fakes.database.outage, &fakes.ids.outage] {
            outage.set(true);
            let failed = fakes.get_customer().execute(UserId::generate()).await;
            outage.set(false);

            assert_eq!(failed.unwrap_err().code(), "BILLING_UNAVAILABLE");
        }
    }
}
