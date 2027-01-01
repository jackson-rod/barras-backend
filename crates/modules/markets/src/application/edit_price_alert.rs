//! `EditPriceAlert`: another price for an alert, which turns it on again (BAR-53 spec §3.11; BAR-57
//! plan R3).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use super::alert_level::judged;
use crate::domain::errors::MarketsError;
use crate::domain::market_number::MarketPrice;
use crate::domain::price_alert::{PriceAlert, PriceAlertId, PriceAsked};
use crate::ports::{MarketStore, PriceAlertStore};

/// The alert and the price it is to wait for, the one it had or another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPriceAlertInput {
    pub user: UserId,
    pub id: PriceAlertId,
    pub price: MarketPrice,
}

/// Judges the price of an alert as a new one's, turns the alert on again and answers it.
pub struct EditPriceAlert {
    pub alerts: Arc<dyn PriceAlertStore>,
    pub markets: Arc<dyn MarketStore>,
    pub clock: Arc<dyn Clock>,
}

impl EditPriceAlert {
    pub async fn execute(&self, input: EditPriceAlertInput) -> Result<PriceAlert, MarketsError> {
        let EditPriceAlertInput { user, id, price } = input;
        // Its instrument never changes, so it is the one that is judged though a write comes between.
        let instrument = self.alerts.find(user, id).await?.instrument.id;
        let now = self.clock.now();
        let asked = PriceAsked { instrument, price };
        let level = judged(&*self.markets, asked, now).await?.level;
        self.alerts.turn_on(user, id, level, now).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{Alerts, assert_code};
    use crate::domain::price_alert::{AlertDirection, AlertState};

    fn edit(alerts: &Alerts) -> EditPriceAlert {
        EditPriceAlert {
            alerts: alerts.store.clone(),
            markets: alerts.markets.clone(),
            clock: alerts.clock.clone(),
        }
    }

    fn input(user: UserId, id: PriceAlertId, price: &str) -> EditPriceAlertInput {
        let price = MarketPrice::parse(price).unwrap();
        EditPriceAlertInput { user, id, price }
    }

    #[tokio::test]
    async fn a_fired_alert_waits_again_judged_by_the_quote_of_now() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        let made = alerts.made(user, "120").await;
        alerts.store.fire(made.id, alerts.clock.now());
        alerts.quote(alerts.instruments[0], 130).await;

        // The same price, which the instrument must now fall to.
        let edited = edit(&alerts).execute(input(user, made.id, "120")).await;

        let edited = edited.unwrap();
        assert_eq!((edited.id, edited.state()), (made.id, AlertState::Waiting));
        assert_eq!(edited.level.direction, AlertDirection::Below);
        assert_eq!(alerts.store.list(user).await.unwrap(), [edited]);
    }

    #[tokio::test]
    async fn a_price_reached_already_leaves_the_alert_as_it_was() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        let made = alerts.made(user, "120").await;
        let refused = edit(&alerts).execute(input(user, made.id, "100")).await;
        assert_code(refused, "ALERT_ALREADY_REACHED");
        assert_eq!(alerts.store.list(user).await.unwrap(), [made]);
    }

    #[tokio::test]
    async fn an_alert_of_nobody_or_of_another_person_is_not_found() {
        let alerts = Alerts::start().await;
        let made = alerts.made(UserId::generate(), "120").await;
        for id in [made.id, PriceAlertId::generate()] {
            let input = input(UserId::generate(), id, "130");
            assert_code(edit(&alerts).execute(input).await, "ALERT_NOT_FOUND");
        }
    }

    #[tokio::test]
    async fn with_50_waiting_a_fired_one_rests_and_a_waiting_one_still_changes() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        let fired = alerts.made(user, "120").await.id;
        alerts.store.fire(fired, alerts.clock.now());
        let mut waiting = fired;
        for _ in 0..50 {
            waiting = alerts.made(user, "120").await.id;
        }
        let refused = edit(&alerts).execute(input(user, fired, "130")).await;
        assert_code(refused, "ALERT_LIMIT_REACHED");
        let changed = edit(&alerts).execute(input(user, waiting, "130")).await;
        assert_eq!(changed.unwrap().id, waiting);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_alerts_or_the_prices_are_down() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        let made = alerts.made(user, "120").await;
        for outage in [&alerts.store.outage, &alerts.markets.instruments.outage] {
            outage.set(true);
            let refused = edit(&alerts).execute(input(user, made.id, "130")).await;
            assert_code(refused, MarketsError::UNAVAILABLE);
            outage.set(false);
        }
    }
}
