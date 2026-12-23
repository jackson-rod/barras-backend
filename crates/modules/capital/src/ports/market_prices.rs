//! `MarketPrices`, where the prices that value a linked investment come from (BAR-32 spec §3.9;
//! ADR-0049). Another module owns them, so the composition root bridges the two.

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use time::Date;

use crate::domain::errors::CapitalError;
use crate::domain::valuation::InstrumentPrice;

/// The market prices of the catalog's instruments. Every failure is `Unavailable`.
#[async_trait]
pub trait MarketPrices: Send + Sync {
    /// The price in force of each of `instruments` that has one, with its closes of `baselines`,
    /// all in one read. No instrument and no day is given twice.
    async fn in_force(
        &self,
        instruments: &[InstrumentId],
        baselines: &[Date],
    ) -> Result<Vec<InstrumentPrice>, CapitalError>;
}
