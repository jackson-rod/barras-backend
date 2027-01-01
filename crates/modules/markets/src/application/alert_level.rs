//! What a price alert is judged by, whether it is made or changed: where its instrument is now
//! (BAR-57 plan R3, R4).

use time::OffsetDateTime;

use crate::domain::errors::MarketsError;
use crate::domain::price_alert::{NewPriceAlert, PriceAsked, judge};
use crate::ports::MarketStore;

/// The instrument asked for, with the price and which way it would be reached at `now`.
pub(super) async fn judged(
    markets: &dyn MarketStore,
    asked: PriceAsked,
    now: OffsetDateTime,
) -> Result<NewPriceAlert, MarketsError> {
    let found = markets.one(asked.instrument).await?;
    let market = found.ok_or(MarketsError::InstrumentNotFound)?.market;
    let level = judge(&market, asked.price, now)?;
    Ok(NewPriceAlert {
        instrument: market.instrument,
        level,
    })
}

#[cfg(test)]
mod tests {
    use barras_kernel::{Clock, InstrumentId};

    use super::*;
    use crate::application::tests::{Alerts, assert_code};
    use crate::domain::market_number::MarketPrice;

    #[tokio::test]
    async fn an_instrument_that_does_not_exist_is_not_found_and_one_without_a_live_price_has_none()
    {
        let alerts = Alerts::start().await;
        let [_, ecopetrol, gone] = alerts.instruments;
        for (instrument, code) in [
            (InstrumentId::generate(), "INSTRUMENT_NOT_FOUND"),
            (ecopetrol, "ALERT_NOT_AVAILABLE"),
            (gone, "ALERT_NOT_AVAILABLE"),
        ] {
            let price = MarketPrice::parse("101").unwrap();
            let asked = PriceAsked { instrument, price };
            let refused = judged(&*alerts.markets, asked, alerts.clock.now()).await;
            assert_code(refused, code);
        }
    }
}
