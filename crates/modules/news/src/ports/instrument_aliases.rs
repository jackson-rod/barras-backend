//! `InstrumentAliases`: the names by which a title mentions an instrument (BAR-32 spec §3.2).

use async_trait::async_trait;

use crate::domain::errors::NewsError;
use crate::domain::tagging::InstrumentAlias;

/// The aliases of the instruments a headline may be tagged with, which markets keeps. Every failure
/// is `Unavailable`.
#[async_trait]
pub trait InstrumentAliases: Send + Sync {
    /// Every alias of every listed instrument, in no order.
    async fn all(&self) -> Result<Vec<InstrumentAlias>, NewsError>;
}
