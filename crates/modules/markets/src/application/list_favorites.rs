//! `ListFavorites`: Favoritos (BAR-32 spec §3.12).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::MarketsError;
use crate::domain::market_listing::MarketListing;
use crate::ports::FavoriteStore;

/// The instruments the person starred, the newest star first, a delisted one included until its
/// star is removed.
pub struct ListFavorites {
    pub favorites: Arc<dyn FavoriteStore>,
}

impl ListFavorites {
    pub async fn execute(&self, user: UserId) -> Result<Vec<MarketListing>, MarketsError> {
        self.favorites.list(user).await
    }
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::ports::QuoteStore;
    use crate::testing::{
        FAKE_DELISTED_AT, FakeFavorites, FakeInstruments, FakeMarkets, sample, sample_quote,
    };

    const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    #[tokio::test]
    async fn the_newest_star_comes_first_with_its_quote_and_a_delisted_one_stays() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let gone = sample("DOGE-USD", "Dogecoin", Crypto);
        let catalog = FakeInstruments::with([bitcoin.clone()]).and_delisted([gone.clone()]);
        let markets = Arc::new(FakeMarkets::of(catalog));
        let quote = sample_quote(bitcoin.id, 5, NOW);
        markets.quotes.save(&[quote]).await.unwrap();
        let favorites = Arc::new(FakeFavorites::over(markets));
        let user = UserId::generate();
        favorites.starred(user, bitcoin.id, NOW);
        favorites.starred(user, gone.id, NOW + Duration::SECOND);
        favorites.starred(UserId::generate(), bitcoin.id, NOW);

        let listed = ListFavorites { favorites }.execute(user).await.unwrap();

        let [first, second] = listed.try_into().unwrap();
        assert_eq!((first.id(), second.id()), (gone.id, bitcoin.id));
        assert_eq!(first.market.delisted_at, Some(FAKE_DELISTED_AT));
        assert_eq!(second.market.delisted_at, None);
        assert_eq!(second.market.quote, Some(quote));
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let favorites = Arc::new(FakeFavorites::default());
        favorites.outage.set(true);
        let result = ListFavorites { favorites }
            .execute(UserId::generate())
            .await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
