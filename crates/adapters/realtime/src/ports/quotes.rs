//! The port of the instruments' latest quotes, which a client gets first when it subscribes
//! (spec §6.5).

use async_trait::async_trait;

use super::{PortError, Tick};

/// The latest quote of each instrument, kept by whoever publishes the ticks. `barras-api`
/// bridges it to Valkey's cache.
#[async_trait]
pub trait Quotes: Send + Sync {
    /// The latest quote of each of `symbols`, in their order, in one call: `None` for a symbol
    /// that has none.
    async fn quotes(&self, symbols: &[&str]) -> Result<Vec<Option<Tick>>, PortError>;
}
