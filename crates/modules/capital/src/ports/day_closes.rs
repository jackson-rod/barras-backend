//! `DayCloses`, where the prices that a day's snapshot values the linked investments with come from
//! (BAR-32 spec §3.9; ADR-0049). A trait apart from `MarketPrices`: another binary asks for it.

use async_trait::async_trait;
use time::Date;

use crate::domain::errors::CapitalError;
use crate::domain::valuation::InstrumentClose;

/// What the catalog's instruments closed a day at. Every failure is `Unavailable`.
#[async_trait]
pub trait DayCloses: Send + Sync {
    /// The close of each instrument that has one for the day of Bogotá, none given twice.
    async fn closes_of(&self, day: Date) -> Result<Vec<InstrumentClose>, CapitalError>;
}
