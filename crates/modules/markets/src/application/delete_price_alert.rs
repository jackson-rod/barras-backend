//! `DeletePriceAlert`: an alert goes, for good (BAR-53 spec §3.11; ADR-0056).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::MarketsError;
use crate::domain::price_alert::PriceAlertId;
use crate::ports::PriceAlertStore;

/// Deletes an alert of the person's, whose id makes no other.
pub struct DeletePriceAlert {
    pub alerts: Arc<dyn PriceAlertStore>,
    pub clock: Arc<dyn Clock>,
}

impl DeletePriceAlert {
    pub async fn execute(&self, user: UserId, id: PriceAlertId) -> Result<(), MarketsError> {
        self.alerts.delete(user, id, self.clock.now()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{Alerts, assert_code};

    #[tokio::test]
    async fn an_alert_goes_alone_and_its_id_stays_spent() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        let input = alerts.input(user, "120");
        alerts.create().execute(input.clone()).await.unwrap();
        let kept = alerts.made(user, "80").await;
        let delete = DeletePriceAlert {
            alerts: alerts.store.clone(),
            clock: alerts.clock.clone(),
        };
        let another = delete.execute(UserId::generate(), input.id).await;
        assert_code(another, "ALERT_NOT_FOUND");

        delete.execute(user, input.id).await.unwrap();

        assert_eq!(alerts.store.list(user).await.unwrap(), [kept]);
        assert_eq!(alerts.store.claims.deleted(user, alerts.clock.now()), 1);
        let again = delete.execute(user, input.id).await;
        assert_code(again, "ALERT_NOT_FOUND");
        assert_code(alerts.create().execute(input).await, "RECORD_DELETED");
        alerts.store.outage.set(true);
        let down = delete.execute(user, PriceAlertId::generate()).await;
        assert_code(down, MarketsError::UNAVAILABLE);
    }
}
