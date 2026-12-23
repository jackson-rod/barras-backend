//! `GetPrices`: what instruments are worth now, and were worth at the end of past days, for the
//! module that values what a person holds (BAR-32 spec §3.9; ADR-0049).

use std::sync::Arc;

use barras_kernel::{Clock, InstrumentId};
use time::Date;

use crate::domain::errors::MarketsError;
use crate::domain::market_quote::{InstrumentPrices, MarketQuote};
use crate::ports::QuoteStore;

/// Each instrument and each day is given once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetPricesInput {
    pub instruments: Vec<InstrumentId>,
    /// The days of Bogotá whose closes are asked for.
    pub days: Vec<Date>,
}

/// Answers, for each instrument, the price in force and the close of each day, in one read.
pub struct GetPrices {
    pub quotes: Arc<dyn QuoteStore>,
    pub clock: Arc<dyn Clock>,
}

impl GetPrices {
    pub async fn execute(
        &self,
        input: GetPricesInput,
    ) -> Result<Vec<InstrumentPrices>, MarketsError> {
        let quoted_after = MarketQuote::in_force_after(self.clock.now());
        self.quotes
            .prices(&input.instruments, &input.days, quoted_after)
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::FixedClock;
    use time::macros::{date, datetime};
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar::{DayClose, InstrumentBar};
    use crate::domain::bar_interval::BarInterval;
    use crate::domain::market_number::MarketPrice;
    use crate::domain::market_quote::PriceInForce;
    use crate::ports::BarStore;
    use crate::testing::{FakeQuotes, sample_bar, sample_quote};

    const NOW: OffsetDateTime = datetime!(2026-12-22 15:00 UTC);
    const DAYS: [Date; 2] = [date!(2026 - 12 - 21), date!(2026 - 12 - 15)];

    async fn prices(
        quotes: &Arc<FakeQuotes>,
        instruments: &[InstrumentId],
    ) -> Result<Vec<InstrumentPrices>, MarketsError> {
        let use_case = GetPrices {
            quotes: quotes.clone(),
            clock: Arc::new(FixedClock::new(NOW)),
        };
        let input = GetPricesInput {
            instruments: instruments.to_vec(),
            days: DAYS.to_vec(),
        };
        use_case.execute(input).await
    }

    fn price(value: u32) -> MarketPrice {
        MarketPrice::new(value.into()).unwrap()
    }

    #[tokio::test]
    async fn a_price_is_in_force_until_7_days_after_its_time() {
        let quotes = Arc::new(FakeQuotes::default());
        let [fresh, last, expired, unquoted] = [(); 4].map(|()| InstrumentId::generate());
        let week_ago = NOW - Duration::days(7);
        let last_at = week_ago + Duration::MICROSECOND;
        quotes
            .save(&[
                sample_quote(fresh, 5, NOW),
                sample_quote(last, 6, last_at),
                sample_quote(expired, 7, week_ago),
            ])
            .await
            .unwrap();

        let prices = prices(&quotes, &[fresh, last, expired, unquoted]).await;

        let in_force: Vec<_> = prices
            .unwrap()
            .iter()
            .map(|prices| (prices.instrument, prices.in_force))
            .collect();
        let at = |value, at| {
            Some(PriceInForce {
                price: price(value),
                at,
            })
        };
        assert_eq!(
            in_force,
            [
                (fresh, at(5, NOW)),
                (last, at(6, last_at)),
                (expired, None),
                (unquoted, None),
            ]
        );
    }

    // A sample's close is its hour in UTC, plus 1.
    #[tokio::test]
    async fn a_day_closes_at_its_last_hour_and_one_without_hours_has_no_close() {
        let quotes = Arc::new(FakeQuotes::default());
        let instrument = InstrumentId::generate();
        let bars = [
            (BarInterval::Hour, datetime!(2026-12-21 05:00 UTC)),
            (BarInterval::Hour, datetime!(2026-12-22 03:00 UTC)),
            (BarInterval::Minute, datetime!(2026-12-22 04:59 UTC)),
            (BarInterval::Hour, datetime!(2026-12-22 05:00 UTC)),
        ]
        .map(|(interval, start)| InstrumentBar {
            instrument,
            bar: sample_bar(interval, start),
        });
        quotes.bars.save(&bars).await.unwrap();

        let prices = prices(&quotes, &[instrument]).await.unwrap();

        let close = DayClose {
            day: DAYS[0],
            close: price(4),
        };
        assert_eq!(prices[0].closes, [close]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let quotes = Arc::new(FakeQuotes::default());
        quotes.outage.set(true);
        assert_code(prices(&quotes, &[]).await, MarketsError::UNAVAILABLE);
    }
}
