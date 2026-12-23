//! `UnstarInstrument`: an instrument leaves the person's favourites (BAR-32 spec §3.12).

use std::sync::Arc;

use barras_kernel::{InstrumentId, UserId};

use crate::domain::errors::MarketsError;
use crate::ports::FavoriteStore;

/// Removes the person's star from an instrument, delisted or not. One not starred, or an id no
/// instrument has, changes nothing.
pub struct UnstarInstrument {
    pub favorites: Arc<dyn FavoriteStore>,
}

impl UnstarInstrument {
    pub async fn execute(
        &self,
        user: UserId,
        instrument: InstrumentId,
    ) -> Result<(), MarketsError> {
        self.favorites.unstar(user, instrument).await
    }
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::testing::FakeFavorites;

    #[tokio::test]
    async fn the_persons_star_goes_alone_and_removing_it_again_changes_nothing() {
        let favorites = Arc::new(FakeFavorites::default());
        let (user, other) = (UserId::generate(), UserId::generate());
        let (removed, kept) = (InstrumentId::generate(), InstrumentId::generate());
        let at = OffsetDateTime::UNIX_EPOCH;
        for (person, instrument) in [(user, removed), (user, kept), (other, removed)] {
            favorites.starred(person, instrument, at);
        }
        let use_case = UnstarInstrument {
            favorites: Arc::clone(&favorites) as _,
        };

        for _ in 0..2 {
            use_case.execute(user, removed).await.unwrap();
            assert_eq!(favorites.stars_of(user), [(kept, at)]);
            assert_eq!(favorites.stars_of(other), [(removed, at)]);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let favorites = Arc::new(FakeFavorites::default());
        favorites.outage.set(true);
        let result = UnstarInstrument { favorites }
            .execute(UserId::generate(), InstrumentId::generate())
            .await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
