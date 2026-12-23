//! `HeadlineCounts`: how much the news names each instrument, which news knows.

use std::collections::HashMap;

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use time::OffsetDateTime;

use crate::domain::errors::MarketsError;

/// The headlines tagged with each instrument, counted, bridged to news by the composition root
/// (BAR-32 spec §3.2).
#[async_trait]
pub trait HeadlineCounts: Send + Sync {
    /// How many headlines published after the time name each instrument; one with none is left
    /// out.
    async fn since(
        &self,
        published_after: OffsetDateTime,
    ) -> Result<HashMap<InstrumentId, u32>, MarketsError>;
}
