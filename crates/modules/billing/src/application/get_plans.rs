//! `GetPlans`: the plans of many people at once, for a job that goes through all of them (BAR-57 plan
//! R8).

use std::collections::HashMap;
use std::sync::Arc;

use barras_kernel::{Clock, Entitlements, UserId};

use crate::domain::errors::BillingError;
use crate::domain::plan::plan_of;
use crate::ports::SubscriptionStore;

/// Reads what is held, as `GetPlan` does of one person, each plan as it stands at one same time.
pub struct GetPlans {
    pub store: Arc<dyn SubscriptionStore>,
    pub clock: Arc<dyn Clock>,
}

impl GetPlans {
    /// The plan of each of `users`: one never read is on Lite.
    pub async fn execute(
        &self,
        users: &[UserId],
    ) -> Result<HashMap<UserId, Entitlements>, BillingError> {
        let readings = self.store.readings(users).await?;
        let now = self.clock.now();
        Ok(users
            .iter()
            .map(|user| (*user, plan_of(readings.get(user), now)))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;
    use crate::testing::{Fakes, subscription};

    #[tokio::test]
    async fn each_person_is_on_the_plan_that_one_reading_alone_would_give_them() {
        let fakes = Fakes::default();
        let [ana, luis] = [1, 2].map(|n| fakes.customer(n));
        fakes.hold(ana, vec![subscription("a")]);
        fakes.hold(luis, Vec::new());
        let users = [ana.user, luis.user, UserId::generate()];

        for days in [0, 400] {
            fakes.clock.advance(Duration::days(days));

            let plans = fakes.get_plans().execute(&users).await.unwrap();

            assert_eq!(plans.len(), 3);
            for user in users {
                let alone = fakes.get_plan().execute(user).await.unwrap();
                assert_eq!(plans[&user], alone);
            }
        }
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.database.outage.set(true);

        let error = fakes.get_plans().execute(&[]).await.unwrap_err();

        assert!(matches!(error, BillingError::Unavailable(_)));
    }
}
