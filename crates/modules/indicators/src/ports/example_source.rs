//! `ExampleSource`, the example port.

use async_trait::async_trait;

use crate::domain::errors::IndicatorsError;

/// Where the example's text comes from. An adapter implements it, and the composition root
/// hands it to the use case.
#[async_trait]
pub trait ExampleSource: Send + Sync {
    /// The example's text.
    async fn text(&self) -> Result<String, IndicatorsError>;
}
