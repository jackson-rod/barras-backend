//! `ListBankRates`: what each bank pays (BAR-32 spec §3.13; BAR-39 plan R10).

use std::sync::Arc;

use barras_kernel::{Clock, bogota_date};

use crate::domain::attribution::Attribution;
use crate::domain::bank_rate::{InstitutionRates, by_institution, oldest_shown};
use crate::domain::errors::IndicatorsError;
use crate::ports::BankRateStore;

/// The rates of each bank, in the order of the kernel's list, and whom they are owed to: no one when
/// there are none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListBankRatesOutput {
    pub items: Vec<InstitutionRates>,
    pub sources: Vec<Attribution>,
}

/// The latest cut of each bank for its savings and for its CDTs, at most 30 days old. A bank with
/// neither is left out.
pub struct ListBankRates {
    pub rates: Arc<dyn BankRateStore>,
    pub attribution: Attribution,
    pub clock: Arc<dyn Clock>,
}

impl ListBankRates {
    pub async fn execute(&self) -> Result<ListBankRatesOutput, IndicatorsError> {
        let today = bogota_date(self.clock.now());
        let latest = self.rates.latest(oldest_shown(today)).await?;
        let items = by_institution(&latest);
        let sources = (!items.is_empty()).then_some(self.attribution);
        Ok(ListBankRatesOutput {
            items,
            sources: sources.into_iter().collect(),
        })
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
    use crate::testing::{BANKS, Fakes, cdt};

    fn fakes() -> Fakes {
        let fakes = Fakes::default();
        // Still the 22nd in Bogotá.
        fakes.clock.set(datetime!(2026-12-23 02:00 UTC));
        fakes
    }

    #[tokio::test]
    async fn a_cut_of_thirty_days_is_shown_and_one_of_thirty_one_is_not() {
        let fakes = fakes();
        let (thirty, older) = (date!(2026 - 11 - 22), date!(2026 - 11 - 21));
        fakes.bank_rates.hold(&[
            bank_rate(Institution::Bbva, cdt(90), thirty, "9.1"),
            bank_rate(Institution::Bbva, BankProduct::Savings, older, "0.1"),
            bank_rate(Institution::ScotiabankColpatria, cdt(90), older, "9.4"),
        ]);

        let output = fakes.list_bank_rates().execute().await.unwrap();

        let [bbva] = output.items.as_slice() else {
            panic!("one bank has a rate to show: {output:?}")
        };
        assert_eq!(bbva.institution, Institution::Bbva);
        assert_eq!(bbva.savings, None);
        assert_eq!(bbva.cdt.as_ref().unwrap().cut_date, thirty);
        assert_eq!(output.sources, [BANKS]);
    }

    /// So that a term the bank no longer sells never stands beside those it does.
    #[tokio::test]
    async fn a_bank_shows_the_terms_of_its_latest_cut_alone() {
        let fakes = fakes();
        let (earlier, latest) = (date!(2026 - 12 - 18), date!(2026 - 12 - 21));
        fakes.bank_rates.hold(&[
            bank_rate(Institution::Bbva, cdt(30), earlier, "8"),
            bank_rate(Institution::Bbva, cdt(90), earlier, "9"),
            bank_rate(Institution::Bbva, cdt(90), latest, "9.1"),
            bank_rate(Institution::Bbva, BankProduct::Savings, earlier, "0.1"),
        ]);

        let output = fakes.list_bank_rates().execute().await.unwrap();

        let bbva = &output.items[0];
        let cdts = bbva.cdt.as_ref().unwrap();
        assert_eq!(cdts.cut_date, latest);
        let terms: Vec<_> = cdts
            .terms
            .iter()
            .map(|of| (of.term.min_days(), of.rate.to_string()))
            .collect();
        assert_eq!(terms, [(90, "9.10".to_owned())]);
        assert_eq!(bbva.savings.unwrap().cut_date, earlier);
    }

    #[tokio::test]
    async fn without_a_rate_it_owes_no_one_and_without_its_store_it_fails() {
        let fakes = fakes();
        let output = fakes.list_bank_rates().execute().await.unwrap();
        assert_eq!((output.items, output.sources), (vec![], vec![]));

        fakes.bank_rates.outage.set(true);
        let result = fakes.list_bank_rates().execute().await;
        assert_code(result, IndicatorsError::UNAVAILABLE);
    }
}
