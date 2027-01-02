//! `WatchlistStore`: the lists of instruments each person made.

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::claim::{Attempt, Made};
use crate::domain::errors::MarketsError;
use crate::domain::watchlist::{WatchedMarkets, Watchlist, WatchlistDetails, WatchlistId};

/// Each person's lists, `WATCHLIST_LIMIT` at most. Every method reads what the last write left, and
/// a list of another person's is not found. Failures answer `MarketsError::Unavailable`.
#[async_trait]
pub trait WatchlistStore: Send + Sync {
    /// The person's lists and what they hold, in a fixed number of queries.
    async fn list(&self, user: UserId) -> Result<WatchedMarkets, MarketsError>;

    /// Makes the list at `at`, once: a repeat answers it as it is now, before anything refuses it.
    /// A first try is refused by what it was judged, then by `watchlist::may_add`, in one step that
    /// no other create of the person's crosses, then by an instrument that does not exist.
    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<WatchlistId, WatchlistDetails>,
        at: OffsetDateTime,
    ) -> Result<Made<Watchlist>, MarketsError>;

    /// Gives the list another name and other instruments, whole.
    async fn edit(
        &self,
        user: UserId,
        list: Watchlist,
        at: OffsetDateTime,
    ) -> Result<Watchlist, MarketsError>;

    /// Deletes the list, whose id stays spent.
    async fn delete(
        &self,
        user: UserId,
        id: WatchlistId,
        at: OffsetDateTime,
    ) -> Result<(), MarketsError>;
}
