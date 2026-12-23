//! `ListMarkets`: a page of Mercados, by name (BAR-32 spec §3.8).

use std::sync::Arc;

use barras_kernel::Page;

use super::ListInstrumentsInput;
use crate::domain::errors::MarketsError;
use crate::domain::market_listing::MarketListing;
use crate::ports::MarketStore;

/// The listed instruments that pass the filter, each with its quote and its sparkline, by name
/// then id, one page at a time. It is asked what `ListInstruments` is.
pub struct ListMarkets {
    pub markets: Arc<dyn MarketStore>,
}

impl ListMarkets {
    pub async fn execute(
        &self,
        input: ListInstrumentsInput,
    ) -> Result<Page<MarketListing>, MarketsError> {
        self.markets
            .page(&input.filter, input.after, input.limit)
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{InstrumentId, PageLimit};
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar::InstrumentBar;
    use crate::domain::bar_interval::BarInterval;
    use crate::domain::instrument::InstrumentFilter;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::ports::{BarStore, QuoteStore};
    use crate::testing::{FakeInstruments, FakeMarkets, sample, sample_bar, sample_quote};

    const NOW: OffsetDateTime = datetime!(2026-12-22 15:00 UTC);

    async fn list(
        markets: &Arc<FakeMarkets>,
        filter: InstrumentFilter,
        limit: u32,
        after: Option<InstrumentId>,
    ) -> Result<Page<MarketListing>, MarketsError> {
        let use_case = ListMarkets {
            markets: markets.clone(),
        };
        let input = ListInstrumentsInput {
            filter,
            limit: PageLimit::new(limit).unwrap(),
            after,
        };
        use_case.execute(input).await
    }

    #[tokio::test]
    async fn each_instrument_has_its_quote_old_or_new_and_the_closes_of_its_last_24_hours() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let ether = sample("ETH-USD", "Ether", Crypto);
        let ecopetrol = sample("ECOPETROL", "Ecopetrol", Stocks);
        let catalog = FakeInstruments::with([&ether, &bitcoin, &ecopetrol].map(Clone::clone));
        let markets = Arc::new(FakeMarkets::of(catalog));
        let old = sample_quote(bitcoin.id, 5, NOW - Duration::days(30));
        markets.quotes.save(&[old]).await.unwrap();
        let hours = |instrument, count: i64| {
            (0..count).map(move |back| InstrumentBar {
                instrument,
                bar: sample_bar(BarInterval::Hour, NOW - Duration::hours(back)),
            })
        };
        let bars: Vec<_> = hours(bitcoin.id, 30).chain(hours(ether.id, 2)).collect();
        markets.bars.save(&bars).await.unwrap();

        let page = list(&markets, InstrumentFilter::default(), 50, None)
            .await
            .unwrap();

        let [first, second, third] = page.items.try_into().unwrap();
        assert_eq!(first.market.instrument, bitcoin);
        assert_eq!(first.market.quote, Some(old));
        let closes = |listing: &MarketListing| -> Vec<String> {
            let closes = listing.sparkline.iter();
            closes.map(|close| close.decimal().to_string()).collect()
        };
        // A sample's close is its hour plus 1: from 16:00 of the day before to 15:00.
        let day: Vec<String> = (17..=24)
            .chain(1..=16)
            .map(|hour: u32| hour.to_string())
            .collect();
        assert_eq!(closes(&first), day);
        assert_eq!((second.market.quote, closes(&second)), (None, vec![]));
        assert_eq!(second.market.instrument, ecopetrol);
        assert_eq!(closes(&third), ["15", "16"]);
        assert_eq!(page.next, None);
    }

    #[tokio::test]
    async fn the_filter_the_limit_and_the_cursor_choose_the_page() {
        let [ada, bitcoin, ether] = [
            ("ADA-USD", "Ada"),
            ("BTC-USD", "Bitcoin"),
            ("ETH-USD", "Ether"),
        ]
        .map(|(symbol, name)| sample(symbol, name, Crypto));
        let ecopetrol = sample("ECOPETROL", "Ecopetrol", Stocks);
        let gone = sample("DOGE-USD", "Dogecoin", Crypto);
        let catalog = [&ada, &bitcoin, &ether, &ecopetrol].map(Clone::clone);
        let markets = FakeMarkets::of(FakeInstruments::with(catalog).and_delisted([gone]));
        let markets = Arc::new(markets);
        let cryptos = InstrumentFilter {
            class: Some(Crypto),
            text: None,
        };

        let first = list(&markets, cryptos.clone(), 2, None).await.unwrap();
        let next = first
            .next
            .map(|next| InstrumentId::parse(next.as_str()).unwrap());
        let last = list(&markets, cryptos, 2, next).await.unwrap();

        let ids =
            |items: &[MarketListing]| -> Vec<_> { items.iter().map(MarketListing::id).collect() };
        assert_eq!(ids(&first.items), [ada.id, bitcoin.id]);
        assert_eq!(next, Some(bitcoin.id));
        assert_eq!((ids(&last.items), last.next), (vec![ether.id], None));
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let markets = Arc::new(FakeMarkets::default());
        markets.instruments.outage.set(true);
        let result = list(&markets, InstrumentFilter::default(), 50, None).await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
