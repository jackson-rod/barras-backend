//! `Conversion`, which turns sums into the currency a person shows their money in (BAR-50 spec §3.6;
//! BAR-51 plan R6). The one conversion is capital's (ADR-0043), so the composition root bridges the
//! two.

use async_trait::async_trait;
use barras_kernel::Currency;

use crate::domain::errors::GoalsError;
use crate::domain::summary::{Converted, CurrencySum};

/// The rates Home uses. Every failure is `Unavailable`.
#[async_trait]
pub trait Conversion: Send + Sync {
    /// Each of `sums` in `into`, in their order, at the rates in force today. One that is in `into`
    /// already is as it is, but for an `into` without a rate, which answers no amount at all.
    async fn convert(&self, sums: &[CurrencySum], into: Currency) -> Result<Converted, GoalsError>;
}
