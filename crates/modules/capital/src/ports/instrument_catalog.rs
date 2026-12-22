//! `InstrumentCatalog`, where the instruments an investment may follow are listed (BAR-32 spec
//! §3.21; BAR-33 plan R9). Another module owns them, so the composition root bridges the two.

use async_trait::async_trait;
use barras_kernel::InstrumentId;

use crate::domain::errors::CapitalError;
use crate::domain::linking::ListedInstrument;

/// Markets' catalog of instruments. Every failure is `Unavailable`.
#[async_trait]
pub trait InstrumentCatalog: Send + Sync {
    /// The class and the currency of the instrument of `id` while the catalog lists it; `None`
    /// when it lists none of that id, delisted or never listed.
    async fn listed(&self, id: InstrumentId) -> Result<Option<ListedInstrument>, CapitalError>;
}
