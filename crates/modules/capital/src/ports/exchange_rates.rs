//! `ExchangeRates`, where the rates that convert a person's money come from (BAR-22 spec §3.6;
//! BAR-26 plan S6). Another module owns them, so the composition root bridges the two.

use async_trait::async_trait;
use time::Date;

use crate::domain::errors::CapitalError;
use crate::domain::exchange_rate::ExchangeRate;

/// The official rates of the offered currencies. Every failure is `Unavailable`.
#[async_trait]
pub trait ExchangeRates: Send + Sync {
    /// The rate in force on each of `days`, one per currency that has one: that of the latest day
    /// at or before it. The peso has none, since every rate is in pesos. The rate of the TRM comes
    /// before those crossed through it, so that its source is credited first.
    async fn in_force(&self, days: &[Date]) -> Result<Vec<ExchangeRate>, CapitalError>;
}
