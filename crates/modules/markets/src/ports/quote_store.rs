//! `QuoteStore`: where the latest quote of each instrument is kept (BAR-34 plan S1, S3).

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use time::{Date, OffsetDateTime};

use crate::domain::errors::MarketsError;
use crate::domain::market_quote::{InstrumentPrices, MarketQuote};

/// The latest quotes. Every failure is `Unavailable`.
#[async_trait]
pub trait QuoteStore: Send + Sync {
    /// Keeps each quote in place of its instrument's, unless the one kept is newer, so that a
    /// write that lands late never moves a quote back. All in one step, or none. No two are of one
    /// instrument.
    async fn save(&self, quotes: &[MarketQuote]) -> Result<(), MarketsError>;

    /// The prices of each instrument, in one read: its quote's when it is of after `quoted_after`,
    /// and, for each of `days`, the close of its last hourly bar in the 7 days that end with that
    /// day of Bogotá (`closing_span_of`), a day with no such bar left out. Each instrument asked for has its answer, one with
    /// neither too. No instrument and no day is given twice.
    async fn prices(
        &self,
        instruments: &[InstrumentId],
        days: &[Date],
        quoted_after: OffsetDateTime,
    ) -> Result<Vec<InstrumentPrices>, MarketsError>;
}
