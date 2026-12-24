//! `BankRateStore`: where the rates of the banks live (BAR-32 spec §3.13).

use async_trait::async_trait;
use time::Date;

use crate::domain::bank_rate::BankRate;
use crate::domain::errors::IndicatorsError;

/// The rates of each bank and product, one a cut. Every failure is `Unavailable`.
#[async_trait]
pub trait BankRateStore: Send + Sync {
    /// Writes the rates in one step, each bank, product and cut given once: one kept already takes
    /// the new rate, since a cut can be corrected.
    async fn upsert(&self, rates: &[BankRate]) -> Result<(), IndicatorsError>;

    /// The rates of the latest cut of each bank for its savings, and of its latest for its CDTs,
    /// whatever terms that cut has, in no order; a cut before `oldest` counts as none.
    async fn latest(&self, oldest: Date) -> Result<Vec<BankRate>, IndicatorsError>;

    /// Deletes the rates of the cuts before `before`, and answers how many they were.
    async fn prune(&self, before: Date) -> Result<u64, IndicatorsError>;
}
