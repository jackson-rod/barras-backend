//! `CreatePriceAlert`: a price that a person asks to be told of (BAR-53 spec §3.11; BAR-57 plan R3
//! to R5).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use super::alert_level::judged;
use crate::domain::claim::{Attempt, Made, may_be_new};
use crate::domain::errors::MarketsError;
use crate::domain::price_alert::{PriceAlert, PriceAlertId, PriceAsked};
use crate::ports::{MarketStore, PriceAlertStore};

/// The alert to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatePriceAlertInput {
    pub user: UserId,
    /// The one the app gave it, the same on every try.
    pub id: PriceAlertId,
    pub asked: PriceAsked,
}

/// Makes an alert of the person's once, however many times it is sent under its id, and answers it
/// as it is now.
pub struct CreatePriceAlert {
    pub alerts: Arc<dyn PriceAlertStore>,
    pub markets: Arc<dyn MarketStore>,
    pub clock: Arc<dyn Clock>,
}

impl CreatePriceAlert {
    pub async fn execute(
        &self,
        input: CreatePriceAlertInput,
    ) -> Result<Made<PriceAlert>, MarketsError> {
        let CreatePriceAlertInput { user, id, asked } = input;
        let now = self.clock.now();
        // For the store to refuse with, once it knows that no earlier try made the alert: prices
        // that cannot be read are told that way too.
        let judged = match may_be_new(id, now) {
            Ok(()) => judged(&*self.markets, asked, now).await,
            Err(refused) => Err(refused),
        };
        let attempt = Attempt {
            id,
            sent: asked.content(),
            judged,
        };
        self.alerts.create(user, attempt, now).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::claim::DELETED_LIMIT;
    use time::Duration;

    use super::*;
    use crate::application::tests::{Alerts, assert_code};
    use crate::domain::price_alert::{AlertDirection, AlertState};

    #[tokio::test]
    async fn an_alert_waits_for_its_price_in_the_direction_the_quote_says() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        for (price, direction) in [
            ("120", AlertDirection::Above),
            ("80", AlertDirection::Below),
        ] {
            let input = alerts.input(user, price);
            let made = alerts.create().execute(input.clone()).await.unwrap();
            let Made::First(alert) = made else {
                unreachable!("the first try")
            };
            assert_eq!(alert.id, input.id);
            assert_eq!(alert.instrument.id, input.asked.instrument);
            assert_eq!(alert.level.price, input.asked.price);
            assert_eq!(alert.level.direction, direction);
            assert_eq!(alert.state(), AlertState::Waiting);
        }
        let reached = alerts.input(user, "100");
        let refused = alerts.create().execute(reached).await;
        assert_code(refused, "ALERT_ALREADY_REACHED");
    }

    #[tokio::test]
    async fn a_repeat_answers_the_alert_as_it_is_now_whatever_refuses_a_first_try() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        let input = alerts.input(user, "120");
        alerts.create().execute(input.clone()).await.unwrap();
        let fired = alerts.clock.now();
        alerts.store.fire(input.id, fired);
        // The id is too old by now, the instrument is past the price, and no quote is recent: then
        // the prices cannot even be read.
        alerts.quote(alerts.instruments[0], 120).await;
        alerts.clock.advance(Duration::days(100));
        for down in [false, true] {
            alerts.markets.instruments.outage.set(down);
            let repeat = alerts.create().execute(input.clone()).await.unwrap();
            assert!(matches!(repeat, Made::Repeat(_)));
            let alert = repeat.into_record();
            assert_eq!(alert.fired_at, Some(fired));
            assert_eq!(alert.level.direction, AlertDirection::Above);
        }

        let other = CreatePriceAlertInput {
            id: input.id,
            ..alerts.input(user, "121")
        };
        let another = CreatePriceAlertInput {
            user: UserId::generate(),
            ..input
        };
        for taken in [other, another] {
            assert_code(alerts.create().execute(taken).await, "RECORD_ID_TAKEN");
        }
    }

    #[tokio::test]
    async fn an_id_of_more_than_90_days_is_refused() {
        let alerts = Alerts::start().await;
        let input = alerts.input(UserId::generate(), "120");
        alerts.clock.advance(Duration::days(91));
        alerts.quote(alerts.instruments[0], 100).await;
        assert_code(alerts.create().execute(input).await, "VALIDATION_FAILED");
    }

    #[tokio::test]
    async fn the_51st_waiting_alert_is_refused_until_one_fires_and_so_is_the_201st() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        for kept in 1..=200 {
            let made = alerts.made(user, "120").await;
            if kept > 150 {
                continue;
            }
            alerts.store.fire(made.id, alerts.clock.now());
        }
        // 50 wait and 200 are kept: one fewer of each is room for one.
        let input = alerts.input(user, "130");
        let create = alerts.create();
        let refused = create.execute(input.clone()).await;
        assert_code(refused, "ALERT_LIMIT_REACHED");
        let waiting = alerts.store.list(user).await.unwrap()[0].id;
        alerts.store.fire(waiting, alerts.clock.now());
        let refused = create.execute(input.clone()).await;
        assert_code(refused, "ALERT_LIMIT_REACHED");
        let now = alerts.clock.now();
        alerts.store.delete(user, waiting, now).await.unwrap();
        assert!(matches!(
            create.execute(input).await.unwrap(),
            Made::First(_)
        ));
        let refused = create.execute(alerts.input(user, "130")).await;
        assert_code(refused, "ALERT_LIMIT_REACHED");
    }

    #[tokio::test]
    async fn whoever_deleted_too_many_records_makes_no_alert() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        let now = alerts.clock.now();
        alerts.store.claims.delete_more(user, DELETED_LIMIT, now);
        let refused = alerts.create().execute(alerts.input(user, "120")).await;
        assert_code(refused, "ALERT_LIMIT_REACHED");
    }

    #[tokio::test]
    async fn an_outage_of_the_alerts_or_of_the_prices_makes_none() {
        let alerts = Alerts::start().await;
        let user = UserId::generate();
        let input = alerts.input(user, "120");
        for outage in [&alerts.store.outage, &alerts.markets.instruments.outage] {
            outage.set(true);
            let refused = alerts.create().execute(input.clone()).await;
            assert_code(refused, MarketsError::UNAVAILABLE);
            outage.set(false);
        }
        assert_eq!(alerts.store.list(user).await.unwrap(), []);
    }
}
