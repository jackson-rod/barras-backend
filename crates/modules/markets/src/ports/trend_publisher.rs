//! `TrendPublisher`: what tells the apps that the top of the trends changed (BAR-32 spec §3.11).

use async_trait::async_trait;

use crate::domain::errors::MarketsError;
use crate::domain::trend::TrendsTop;

/// The realtime side of the trends. Every failure is `Unavailable`.
#[async_trait]
pub trait TrendPublisher: Send + Sync {
    /// Sends the top to everyone who subscribes to the trends.
    async fn publish(&self, top: &TrendsTop) -> Result<(), MarketsError>;
}
