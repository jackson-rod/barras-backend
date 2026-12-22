//! `QuotePublisher`: what tells the apps of a quote (BAR-34 plan S3, S14).

use async_trait::async_trait;

use crate::domain::errors::MarketsError;
use crate::domain::instrument::SourcedInstrument;
use crate::domain::market_quote::MarketQuote;

/// The realtime side of the quotes. Every failure is `Unavailable`.
#[async_trait]
pub trait QuotePublisher: Send + Sync {
    /// Sends the instrument's quote as a tick, and keeps it as the latest value, which a person who
    /// subscribes gets first. The instrument is the quote's own: it gives the symbol and the
    /// currency, which the quote lacks.
    async fn publish(
        &self,
        instrument: &SourcedInstrument,
        quote: &MarketQuote,
    ) -> Result<(), MarketsError>;
}
