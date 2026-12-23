//! `GetMarket`: an instrument's page (BAR-32 spec §3.8; BAR-36 plan R3).

use std::sync::Arc;

use barras_kernel::{InstrumentId, UserId};

use crate::domain::errors::MarketsError;
use crate::domain::market_listing::{Attribution, QuotedInstrument};
use crate::ports::{FavoriteStore, MarketStore};

/// The instrument with an id, delisted or not, its quote, in force or not, and whether the person
/// starred it.
pub struct GetMarket {
    pub markets: Arc<dyn MarketStore>,
    pub favorites: Arc<dyn FavoriteStore>,
    /// Whom the prices of each source are owed to, by the source's code in the catalog.
    pub attributions: Vec<(&'static str, Attribution)>,
}

/// An instrument's page, and whom what it shows is owed to: nobody, when no source prices it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetMarketOutput {
    pub market: QuotedInstrument,
    pub favorite: bool,
    pub attributions: Vec<Attribution>,
}

impl GetMarket {
    pub async fn execute(
        &self,
        user: UserId,
        id: InstrumentId,
    ) -> Result<GetMarketOutput, MarketsError> {
        let market = self
            .markets
            .one(id)
            .await?
            .ok_or(MarketsError::InstrumentNotFound)?;
        let favorite = self.favorites.is_starred(user, id).await?;
        let attributions = self
            .attributions
            .iter()
            .filter(|(source, _)| market.source.as_deref() == Some(source))
            .map(|(_, attribution)| *attribution)
            .collect();
        Ok(GetMarketOutput {
            market,
            favorite,
            attributions,
        })
    }
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::ports::QuoteStore;
    use crate::testing::{
        FAKE_DELISTED_AT, FAKE_SOURCE, FakeFavorites, FakeInstruments, FakeMarkets, sample,
        sample_quote,
    };

    const OWED: Attribution = Attribution {
        source: "Bitstamp",
        text: "Market data by Bitstamp",
        link: "https://www.bitstamp.net",
    };

    /// The page over these markets, for a person who starred nothing.
    fn page_on(markets: FakeMarkets) -> GetMarket {
        page_with(markets, Arc::default())
    }

    fn page_with(markets: FakeMarkets, favorites: Arc<FakeFavorites>) -> GetMarket {
        let another = Attribution {
            source: "Another",
            ..OWED
        };
        GetMarket {
            markets: Arc::new(markets),
            favorites,
            attributions: vec![("another", another), (FAKE_SOURCE, OWED)],
        }
    }

    #[tokio::test]
    async fn a_page_has_the_quote_and_whom_it_is_owed_to_and_a_stock_neither() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let ecopetrol = sample("ECOPETROL", "Ecopetrol", Stocks);
        let catalog = FakeInstruments::with([bitcoin.clone(), ecopetrol.clone()]);
        let markets = FakeMarkets::of(catalog);
        let quote = sample_quote(bitcoin.id, 5, OffsetDateTime::UNIX_EPOCH);
        markets.quotes.save(&[quote]).await.unwrap();
        let use_case = page_on(markets);

        let page = use_case
            .execute(UserId::generate(), bitcoin.id)
            .await
            .unwrap();
        assert_eq!(page.market.quote, Some(quote));
        assert_eq!(
            (page.market.instrument, page.market.delisted_at),
            (bitcoin, None)
        );
        assert_eq!(page.attributions, [OWED]);

        let page = use_case
            .execute(UserId::generate(), ecopetrol.id)
            .await
            .unwrap();
        assert_eq!((page.market.quote, page.attributions), (None, vec![]));
    }

    #[tokio::test]
    async fn a_delisted_instrument_keeps_its_page_and_an_id_of_none_is_not_found() {
        let gone = sample("DOGE-USD", "Dogecoin", Crypto);
        let catalog = FakeInstruments::default().and_delisted([gone.clone()]);
        let use_case = page_on(FakeMarkets::of(catalog));

        let page = use_case.execute(UserId::generate(), gone.id).await.unwrap();
        assert_eq!(page.market.delisted_at, Some(FAKE_DELISTED_AT));

        let unknown = use_case
            .execute(UserId::generate(), InstrumentId::generate())
            .await;
        assert_code(unknown, MarketsError::INSTRUMENT_NOT_FOUND);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let markets = FakeMarkets::default();
        markets.instruments.outage.set(true);
        let result = page_on(markets)
            .execute(UserId::generate(), InstrumentId::generate())
            .await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }

    #[tokio::test]
    async fn a_page_says_whether_the_person_themselves_starred_the_instrument() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let (user, other) = (UserId::generate(), UserId::generate());
        let favorites = Arc::new(FakeFavorites::default());
        favorites.starred(user, bitcoin.id, OffsetDateTime::UNIX_EPOCH);
        let markets = FakeMarkets::of(FakeInstruments::with([bitcoin.clone()]));
        let use_case = page_with(markets, Arc::clone(&favorites));

        assert!(use_case.execute(user, bitcoin.id).await.unwrap().favorite);
        assert!(!use_case.execute(other, bitcoin.id).await.unwrap().favorite);

        favorites.outage.set(true);
        let result = use_case.execute(user, bitcoin.id).await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
