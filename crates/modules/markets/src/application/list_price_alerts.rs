//! `ListPriceAlerts`: what a person asked to be told of (BAR-53 spec §3.11).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::MarketsError;
use crate::domain::price_alert::PriceAlert;
use crate::ports::PriceAlertStore;

/// Every alert of the person's, the newest first, those that wait and those that fired.
pub struct ListPriceAlerts {
    pub alerts: Arc<dyn PriceAlertStore>,
}

impl ListPriceAlerts {
    pub async fn execute(&self, user: UserId) -> Result<Vec<PriceAlert>, MarketsError> {
        self.alerts.list(user).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Clock;

    use super::*;
    use crate::application::tests::{Alerts, assert_code};

    #[tokio::test]
    async fn the_newest_comes_first_and_a_fired_one_stays() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        let first = alerts.made(user, "120").await.id;
        let second = alerts.made(user, "80").await.id;
        alerts.made(UserId::generate(), "90").await;
        let now = alerts.clock.now();
        alerts.store.fire(first, now);

        let list = ListPriceAlerts {
            alerts: alerts.store.clone(),
        };
        let listed = list.execute(user).await.unwrap();

        let listed: Vec<_> = listed.iter().map(|one| (one.id, one.fired_at)).collect();
        assert_eq!(listed, [(second, None), (first, Some(now))]);
        alerts.store.outage.set(true);
        assert_code(list.execute(user).await, MarketsError::UNAVAILABLE);
    }
}
