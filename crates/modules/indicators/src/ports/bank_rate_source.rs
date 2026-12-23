//! `BankRateSource`: where the rates of the banks come from (BAR-32 spec §3.13).

use async_trait::async_trait;
use time::Date;

use crate::domain::bank_rate::PublishedRate;
use crate::domain::errors::IndicatorsError;

/// The rates the banks report to the Superintendencia Financiera. Every failure is
/// `BankRatesFailed`.
#[async_trait]
pub trait BankRateSource: Send + Sync {
    /// The rates of the cuts from `from` on, of the banks and the products Barras keeps, as
    /// published, each bank, product and cut once, in no order: `BankRate::read` judges each.
    async fn rates(&self, from: Date) -> Result<Vec<PublishedRate>, IndicatorsError>;
}
