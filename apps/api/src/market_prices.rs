//! Capital's `MarketPrices`, bridged to the quotes and the bars markets keeps (ADR-0049; BAR-36 plan
//! R8): a module depends on no other, so the composition root hands the call of the port to
//! markets' use case, and the answer back in capital's terms.

use async_trait::async_trait;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::exchange_rate::Attribution;
use barras_capital::domain::valuation::{DayClose, InstrumentPrice};
use barras_capital::ports::MarketPrices;
use barras_kernel::InstrumentId;
use barras_markets::application::{GetPrices, GetPricesInput};
use barras_markets::domain::market_listing::{self, SourceAttributions};
use barras_markets::domain::market_quote::InstrumentPrices;
use time::Date;

/// The prices of the catalog's instruments, as markets answers them, each with whom it is owed to.
pub(crate) struct QuotedPrices {
    pub(crate) prices: GetPrices,
    pub(crate) attributions: SourceAttributions,
}

#[async_trait]
impl MarketPrices for QuotedPrices {
    async fn in_force(
        &self,
        instruments: &[InstrumentId],
        baselines: &[Date],
    ) -> Result<Vec<InstrumentPrice>, CapitalError> {
        let input = GetPricesInput {
            instruments: instruments.to_vec(),
            days: baselines.to_vec(),
        };
        let prices = self.prices.execute(input).await;
        let prices = prices.map_err(|cause| CapitalError::Unavailable(Box::new(cause)))?;
        let priced = prices.into_iter().filter_map(|prices| {
            let owed = self.attributions.of(prices.source.as_deref());
            in_capital_s_terms(prices, owed)
        });
        Ok(priced.collect())
    }
}

/// The prices as capital reads them; none without a quote in force, since its closes alone value
/// nothing.
fn in_capital_s_terms(
    prices: InstrumentPrices,
    owed: Vec<market_listing::Attribution>,
) -> Option<InstrumentPrice> {
    let quoted = prices.in_force?;
    let closes = prices.closes.into_iter().map(|closed| DayClose {
        day: closed.day,
        price: closed.close.decimal(),
    });
    let attributions = owed.into_iter().map(|owed| Attribution {
        source: owed.source,
        text: owed.text,
        link: owed.link,
    });
    Some(InstrumentPrice {
        instrument: prices.instrument,
        price: quoted.price.decimal(),
        quote_at: quoted.at,
        closes: closes.collect(),
        attributions: attributions.collect(),
    })
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;
    use std::sync::Arc;

    use barras_adapter_providers::BITSTAMP_ATTRIBUTION;
    use barras_kernel::{AppError as _, FixedClock};
    use barras_markets::domain::bar::InstrumentBar;
    use barras_markets::domain::bar_interval::BarInterval;
    use barras_markets::domain::errors::MarketsError;
    use barras_markets::ports::{BarStore as _, QuoteStore as _};
    use barras_markets::testing::{FakeQuotes, sample_bar, sample_quote};
    use time::macros::{date, datetime};
    use time::{Duration, OffsetDateTime};

    use super::*;

    const NOW: OffsetDateTime = datetime!(2026-12-22 15:00 UTC);

    fn bridge(quotes: &Arc<FakeQuotes>) -> QuotedPrices {
        QuotedPrices {
            prices: GetPrices {
                quotes: quotes.clone(),
                clock: Arc::new(FixedClock::new(NOW)),
            },
            attributions: crate::markets::attributions(),
        }
    }

    #[tokio::test]
    async fn a_quote_in_force_answers_its_price_and_its_closes_and_any_other_is_left_out() {
        let quotes = Arc::new(FakeQuotes::default());
        let [quoted, expired, unquoted] = [(); 3].map(|()| InstrumentId::generate());
        let week_ago = NOW - Duration::days(7);
        let saved = [
            sample_quote(quoted, 5, NOW),
            sample_quote(expired, 6, week_ago),
        ];
        quotes.save(&saved).await.unwrap();
        // A sample's close is its hour in UTC, plus 1.
        let bars = [quoted, expired].map(|instrument| InstrumentBar {
            instrument,
            bar: sample_bar(BarInterval::Hour, datetime!(2026-12-22 04:00 UTC)),
        });
        quotes.bars.save(&bars).await.unwrap();
        let day = date!(2026 - 12 - 21);

        let prices = bridge(&quotes)
            .in_force(&[quoted, expired, unquoted], &[day])
            .await
            .unwrap();

        let expected = InstrumentPrice {
            instrument: quoted,
            price: 5.into(),
            quote_at: NOW,
            closes: vec![DayClose {
                day,
                price: 5.into(),
            }],
            attributions: vec![Attribution {
                source: "Bitstamp",
                text: BITSTAMP_ATTRIBUTION.text,
                link: BITSTAMP_ATTRIBUTION.link,
            }],
        };
        assert_eq!(prices, [expected]);
    }

    #[tokio::test]
    async fn markets_failing_is_capital_unavailable_and_keeps_why() {
        let quotes = Arc::new(FakeQuotes::default());
        quotes.outage.set(true);

        let failure = bridge(&quotes).in_force(&[], &[]).await.unwrap_err();

        assert_eq!(failure.code(), CapitalError::UNAVAILABLE);
        let cause = failure.source().unwrap();
        assert!(cause.is::<MarketsError>(), "{cause}");
    }
}
