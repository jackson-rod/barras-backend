//! `ListPopular`: the most traded cryptos, the same for everyone (BAR-32 spec §3.8; BAR-36 plan
//! R2).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::errors::MarketsError;
use crate::domain::market_listing::MarketListing;
use crate::domain::market_quote::MarketQuote;
use crate::ports::MarketStore;

/// How many instruments are popular.
const POPULAR: u32 = 10;

/// The 10 listed cryptos of most quote volume over 24 hours, of those with a quote in force. The
/// volumes are compared as they stand: every listed crypto is priced in dollars.
pub struct ListPopular {
    pub markets: Arc<dyn MarketStore>,
    pub clock: Arc<dyn Clock>,
}

impl ListPopular {
    pub async fn execute(&self) -> Result<Vec<MarketListing>, MarketsError> {
        let quoted_after = MarketQuote::in_force_after(self.clock.now());
        self.markets.popular(quoted_after, POPULAR).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::FixedClock;
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument::Instrument;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::domain::market_number::MarketNumber;
    use crate::ports::QuoteStore;
    use crate::testing::{FakeInstruments, FakeMarkets, sample, sample_quote};

    const NOW: OffsetDateTime = datetime!(2026-12-22 15:00 UTC);

    fn traded(instrument: &Instrument, volume: u32, at: OffsetDateTime) -> MarketQuote {
        MarketQuote {
            quote_volume_24h: MarketNumber::new(volume.into()).unwrap(),
            ..sample_quote(instrument.id, 5, at)
        }
    }

    async fn popular(markets: &Arc<FakeMarkets>) -> Result<Vec<MarketListing>, MarketsError> {
        let use_case = ListPopular {
            markets: markets.clone(),
            clock: Arc::new(FixedClock::new(NOW)),
        };
        use_case.execute().await
    }

    #[tokio::test]
    async fn the_ten_of_most_volume_come_first_to_last() {
        let coins: Vec<_> = (0..12)
            .map(|index| sample(&format!("C{index}"), "Coin", Crypto))
            .collect();
        let markets = Arc::new(FakeMarkets::of(FakeInstruments::with(coins.clone())));
        let quotes: Vec<_> = (0..)
            .zip(&coins)
            .map(|(volume, coin)| traded(coin, volume, NOW))
            .collect();
        markets.quotes.save(&quotes).await.unwrap();

        let popular = popular(&markets).await.unwrap();

        let ids: Vec<_> = popular.iter().map(MarketListing::id).collect();
        let most: Vec<_> = coins.iter().rev().take(10).map(|coin| coin.id).collect();
        assert_eq!(ids, most);
        assert_eq!(popular[0].market.quote, Some(quotes[11]));
    }

    #[tokio::test]
    async fn a_stock_a_delisted_crypto_and_one_without_a_quote_in_force_are_left_out() {
        let [kept, expired, unquoted, gone] =
            ["KEPT", "EXPIRED", "UNQUOTED", "GONE"].map(|symbol| sample(symbol, "Coin", Crypto));
        let stock = sample("ECOPETROL", "Ecopetrol", Stocks);
        let listed = [&kept, &expired, &unquoted, &stock].map(Clone::clone);
        let catalog = FakeInstruments::with(listed).and_delisted([gone.clone()]);
        let markets = Arc::new(FakeMarkets::of(catalog));
        let week_ago = NOW - Duration::days(7);
        markets
            .quotes
            .save(&[
                traded(&kept, 1, week_ago + Duration::SECOND),
                traded(&expired, 2, week_ago),
                traded(&gone, 3, NOW),
                traded(&stock, 4, NOW),
            ])
            .await
            .unwrap();

        let popular = popular(&markets).await.unwrap();

        let ids: Vec<_> = popular.iter().map(MarketListing::id).collect();
        assert_eq!(ids, [kept.id]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let markets = Arc::new(FakeMarkets::default());
        markets.instruments.outage.set(true);
        assert_code(popular(&markets).await, MarketsError::UNAVAILABLE);
    }
}
