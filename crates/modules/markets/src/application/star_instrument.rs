//! `StarInstrument`: an instrument joins the person's favourites (BAR-32 spec §3.12).

use std::sync::Arc;

use barras_kernel::{Clock, InstrumentId, UserId};

use crate::domain::errors::MarketsError;
use crate::ports::FavoriteStore;

/// Stars a listed instrument, `FAVORITE_LIMIT` a person at most. One starred already stays as it
/// is, at the limit and delisted too.
pub struct StarInstrument {
    pub favorites: Arc<dyn FavoriteStore>,
    pub clock: Arc<dyn Clock>,
}

impl StarInstrument {
    pub async fn execute(
        &self,
        user: UserId,
        instrument: InstrumentId,
    ) -> Result<(), MarketsError> {
        self.favorites
            .star(user, instrument, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::FixedClock;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::favorite::FAVORITE_LIMIT;
    use crate::domain::instrument::Instrument;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::testing::{FakeFavorites, FakeInstruments, FakeMarkets, sample};

    const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn starring(catalog: FakeInstruments) -> (StarInstrument, Arc<FakeFavorites>) {
        let favorites = Arc::new(FakeFavorites::over(Arc::new(FakeMarkets::of(catalog))));
        let use_case = StarInstrument {
            favorites: Arc::clone(&favorites) as _,
            clock: Arc::new(FixedClock::new(NOW)),
        };
        (use_case, favorites)
    }

    fn coins(count: usize) -> Vec<Instrument> {
        let coin = |index| sample(&format!("C{index}"), "Coin", Crypto);
        (0..count).map(coin).collect()
    }

    #[tokio::test]
    async fn a_star_is_kept_at_the_clocks_time_and_a_second_one_changes_nothing() {
        let coin = sample("BTC-USD", "Bitcoin", Crypto);
        let (use_case, favorites) = starring(FakeInstruments::with([coin.clone()]));
        let (user, earlier) = (UserId::generate(), NOW - Duration::DAY);

        use_case.execute(user, coin.id).await.unwrap();
        assert_eq!(favorites.stars_of(user), [(coin.id, NOW)]);

        let before = UserId::generate();
        favorites.starred(before, coin.id, earlier);
        use_case.execute(before, coin.id).await.unwrap();
        assert_eq!(favorites.stars_of(before), [(coin.id, earlier)]);
    }

    #[tokio::test]
    async fn the_51st_is_refused_while_one_starred_already_still_passes() {
        let coins = coins(FAVORITE_LIMIT + 1);
        let (use_case, favorites) = starring(FakeInstruments::with(coins.clone()));
        let user = UserId::generate();
        for coin in &coins[..FAVORITE_LIMIT] {
            use_case.execute(user, coin.id).await.unwrap();
        }

        let refused = use_case.execute(user, coins[FAVORITE_LIMIT].id).await;
        use_case.execute(user, coins[0].id).await.unwrap();

        assert_code(refused, MarketsError::FAVORITE_LIMIT_REACHED);
        assert_eq!(favorites.stars_of(user).len(), FAVORITE_LIMIT);
    }

    #[tokio::test]
    async fn a_delisted_instrument_takes_no_new_star_and_an_unknown_id_none() {
        let gone = sample("DOGE-USD", "Dogecoin", Crypto);
        let (use_case, favorites) =
            starring(FakeInstruments::default().and_delisted([gone.clone()]));
        let user = UserId::generate();

        for id in [gone.id, InstrumentId::generate()] {
            let refused = use_case.execute(user, id).await;
            assert_code(refused, MarketsError::INSTRUMENT_NOT_FOUND);
        }

        favorites.starred(user, gone.id, NOW);
        use_case.execute(user, gone.id).await.unwrap();
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let (use_case, favorites) = starring(FakeInstruments::default());
        favorites.outage.set(true);
        let result = use_case.execute(UserId::generate(), InstrumentId::generate());
        assert_code(result.await, MarketsError::UNAVAILABLE);
    }
}
