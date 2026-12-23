//! `MarketStore`: where Mercados reads the instruments with their prices (BAR-36 plan, Shapes).

use async_trait::async_trait;
use barras_kernel::{InstrumentId, Page, PageLimit};
use time::OffsetDateTime;

use crate::domain::errors::MarketsError;
use crate::domain::instrument::InstrumentFilter;
use crate::domain::market_listing::MarketListing;
use crate::domain::trend::TrendingInstrument;

/// The instruments with their quotes and their sparklines, each method in one read. A quote is
/// answered whether or not it is in force, but where a method says so. Every failure is
/// `Unavailable`.
#[async_trait]
pub trait MarketStore: Send + Sync {
    /// The listed instruments that pass the filter: the page `InstrumentStore::page` gives, with
    /// the same order, filter and cursor.
    async fn page(
        &self,
        filter: &InstrumentFilter,
        after: Option<InstrumentId>,
        limit: PageLimit,
    ) -> Result<Page<MarketListing>, MarketsError>;

    /// The listed cryptos whose quote's time is after the one given, at most `limit`: those of
    /// most quote volume over 24 hours first, then by id.
    async fn popular(
        &self,
        quoted_after: OffsetDateTime,
        limit: u32,
    ) -> Result<Vec<MarketListing>, MarketsError>;

    /// The instrument with the id, listed or delisted, with its trend; none when no instrument has
    /// it.
    async fn one(&self, id: InstrumentId) -> Result<Option<TrendingInstrument>, MarketsError>;
}
