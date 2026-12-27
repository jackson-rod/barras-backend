//! `TrendStore`: where the ranking of the trends is kept, and what it is made from (BAR-38 plan R4
//! to R6).

use std::ops::Range;

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use time::OffsetDateTime;

use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::domain::trend::{TrendActivity, TrendListing, TrendRanking};
use crate::domain::trend_history::TrendPoint;

/// The last ranking, whole, and the ranking of each hour. Every failure is `Unavailable`.
#[async_trait]
pub trait TrendStore: Send + Sync {
    /// What each listed instrument did, of those whose quote's time is after the one given, in any
    /// order, in one read. Its days are those whose bar starts within the span.
    async fn activity(
        &self,
        quoted_after: OffsetDateTime,
        days: Range<OffsetDateTime>,
    ) -> Result<Vec<TrendActivity>, MarketsError>;

    /// Keeps the ranking in place of the last one, and, when no ranking of its hour is kept, as
    /// the hour's too (R6). All in one step, or none, which no other replacement crosses. Answers
    /// the instruments of the last one's top, in its order.
    async fn replace(&self, ranking: &TrendRanking) -> Result<Vec<InstrumentId>, MarketsError>;

    /// The first of the last ranking, at most `limit`, but for the instruments delisted since.
    async fn list(&self, limit: u32) -> Result<Vec<TrendListing>, MarketsError>;

    /// The instrument's place in each interval that starts within the span and in which it was
    /// ranked, the oldest first, as `TrendPoint` says; a day is Bogotá's. None when no instrument,
    /// listed or delisted, has the id.
    async fn history(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        starts: Range<OffsetDateTime>,
    ) -> Result<Option<Vec<TrendPoint>>, MarketsError>;

    /// Deletes the rankings of the hours before the time, and answers how many places they had.
    async fn prune_history(&self, before: OffsetDateTime) -> Result<u64, MarketsError>;
}
