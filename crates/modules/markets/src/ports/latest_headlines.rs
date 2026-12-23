//! `LatestHeadlines`: the news of an instrument, which news keeps.

use async_trait::async_trait;
use barras_kernel::InstrumentId;

use crate::domain::errors::MarketsError;
use crate::domain::market_headline::MarketHeadline;

/// The headlines tagged with an instrument, bridged to news by the composition root (BAR-32 spec
/// §3.2).
#[async_trait]
pub trait LatestHeadlines: Send + Sync {
    /// The instrument's `LATEST_HEADLINES` newest, the newest first, or as many as there are: none
    /// for an id of no instrument.
    async fn of(&self, instrument: InstrumentId) -> Result<Vec<MarketHeadline>, MarketsError>;
}
