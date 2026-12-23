//! `FavoriteStore`: the instruments each person starred.

use async_trait::async_trait;
use barras_kernel::{InstrumentId, UserId};
use time::OffsetDateTime;

use crate::domain::errors::MarketsError;
use crate::domain::market_listing::MarketListing;

/// Each person's favourites, `FAVORITE_LIMIT` at most. Every method reads what the last write
/// left. Failures answer `MarketsError::Unavailable`.
#[async_trait]
pub trait FavoriteStore: Send + Sync {
    /// The person's favourites, delisted ones included, the newest star first.
    async fn list(&self, user: UserId) -> Result<Vec<MarketListing>, MarketsError>;

    async fn is_starred(
        &self,
        user: UserId,
        instrument: InstrumentId,
    ) -> Result<bool, MarketsError>;

    /// Stars the instrument at `at`, as `favorite::star` decides, in one step that no other star
    /// of the person's crosses. One starred already keeps the time of its star.
    async fn star(
        &self,
        user: UserId,
        instrument: InstrumentId,
        at: OffsetDateTime,
    ) -> Result<(), MarketsError>;

    /// Removes the star; an instrument not starred changes nothing.
    async fn unstar(&self, user: UserId, instrument: InstrumentId) -> Result<(), MarketsError>;
}
