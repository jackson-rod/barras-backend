//! `PruneBankRates`: the cuts past their time (BAR-39 plan R12).

use std::sync::Arc;

use barras_kernel::{Clock, bogota_date};
use time::Duration;

use crate::domain::errors::IndicatorsError;
use crate::ports::BankRateStore;

/// How long a cut is kept (BAR-32 spec §3.13).
const KEPT_FOR: Duration = Duration::days(400);

/// Deletes the rates of the cuts more than 400 days old, and answers how many they were.
pub struct PruneBankRates {
    pub rates: Arc<dyn BankRateStore>,
    pub clock: Arc<dyn Clock>,
}

impl PruneBankRates {
    pub async fn execute(&self) -> Result<u64, IndicatorsError> {
        let today = bogota_date(self.clock.now());
        self.rates.prune(today.saturating_sub(KEPT_FOR)).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Institution;
    use time::macros::{date, datetime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bank_rate::BankProduct;
    use crate::domain::bank_rate::tests::bank_rate;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn it_deletes_the_cuts_more_than_400_days_old() {
        let fakes = Fakes::default();
        // Still the 22nd in Bogotá.
        fakes.clock.set(datetime!(2026-12-23 02:00 UTC));
        let [old, kept] = [date!(2025 - 11 - 16), date!(2025 - 11 - 17)]
            .map(|cut| bank_rate(Institution::Nu, BankProduct::Savings, cut, "9"));
        fakes.bank_rates.hold(&[old, kept]);

        assert_eq!(fakes.prune_bank_rates().execute().await.unwrap(), 1);
        assert_eq!(fakes.bank_rates.kept(), [kept]);

        fakes.bank_rates.outage.set(true);
        let result = fakes.prune_bank_rates().execute().await;
        assert_code(result, IndicatorsError::UNAVAILABLE);
    }
}
