//! `QuoteStore`: where the latest quote of each instrument is kept (BAR-34 plan S1, S3).

use async_trait::async_trait;

use crate::domain::errors::MarketsError;
use crate::domain::market_quote::MarketQuote;

/// The latest quotes. Every failure is `Unavailable`.
#[async_trait]
pub trait QuoteStore: Send + Sync {
    /// Keeps each quote in place of its instrument's, unless the one kept is newer, so that a
    /// write that lands late never moves a quote back. All in one step, or none. No two are of one
    /// instrument.
    async fn save(&self, quotes: &[MarketQuote]) -> Result<(), MarketsError>;
}
