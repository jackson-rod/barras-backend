//! `StoreBankRates`: a run of the banks' rates (BAR-39 plan R9, R10).

use std::collections::HashSet;
use std::sync::Arc;

use barras_kernel::{Clock, Institution, bogota_date};
use time::Duration;

use super::nothing_kept::NothingKept;
use crate::domain::bank_rate::{BankRate, LeftOutRate};
use crate::domain::errors::IndicatorsError;
use crate::ports::{BankRateSource, BankRateStore};

/// How many days before the run's its first cut is, so that a run missed, or a cut corrected, is
/// mended by the next (R9).
const DAYS_BACK: Duration = Duration::days(10);

/// How many rates were written, and those left out, in the order the source gave them. A rate of 0
/// is in neither: it means that nothing was taken. And the banks the source gave no row of in the
/// days read, whatever a row's rate: one that is gone from the source would otherwise be missed only
/// when its last cut is no longer shown (R8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreBankRatesOutput {
    pub written: usize,
    pub left_out: Vec<LeftOutRate>,
    pub missing: Vec<Institution>,
}

/// Reads the cuts of the last 10 days and writes their rates. Done twice, it changes nothing.
pub struct StoreBankRates {
    pub source: Arc<dyn BankRateSource>,
    pub rates: Arc<dyn BankRateStore>,
    pub clock: Arc<dyn Clock>,
}

impl StoreBankRates {
    pub async fn execute(&self) -> Result<StoreBankRatesOutput, IndicatorsError> {
        let today = bogota_date(self.clock.now());
        let from = today.saturating_sub(DAYS_BACK);
        let mut rates = Vec::new();
        let mut left_out = Vec::new();
        let mut reported = HashSet::new();
        for published in self.source.rates(from).await? {
            if (from..=today).contains(&published.cut_date) {
                reported.insert(published.institution);
            }
            match BankRate::read(&published, from, today) {
                Ok(rate) => rates.extend(rate),
                Err(rate) => left_out.push(rate),
            }
        }
        if rates.is_empty() {
            let reasons = left_out.iter().map(|rate| rate.reason);
            return Err(IndicatorsError::BankRatesFailed(NothingKept::cause(
                reasons,
            )));
        }
        self.rates.upsert(&rates).await?;
        let mut missing = self.source.institutions();
        missing.retain(|institution| !reported.contains(institution));
        Ok(StoreBankRatesOutput {
            written: rates.len(),
            left_out,
            missing,
        })
    }
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime};
    use time::{Date, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bank_rate::PublishedRate;
    use crate::domain::bank_rate::tests::bank_rate;
    use crate::domain::left_out::LeftOut;
    use crate::domain::rate::tests::decimal;
    use crate::testing::{Fakes, cdt};

    /// The evening of 22 December in Bogotá, already the 23rd in UTC.
    const NOW: OffsetDateTime = datetime!(2026-12-23 02:00 UTC);
    const CUT: Date = date!(2026 - 12 - 21);

    fn published(min_days: u16, cut_date: Date, rate: &str) -> PublishedRate {
        PublishedRate {
            institution: Institution::Bancolombia,
            product: cdt(min_days),
            cut_date,
            rate: Some(decimal(rate)),
        }
    }

    fn fakes_answering(rates: Vec<PublishedRate>) -> Fakes {
        let fakes = Fakes::default();
        fakes.clock.set(NOW);
        fakes.bank_source.answer(rates);
        fakes
    }

    #[tokio::test]
    async fn it_writes_the_cuts_of_ten_days_but_the_zeros_and_those_it_cannot_read() {
        let fakes = fakes_answering(vec![
            published(90, CUT, "9.1"),
            published(180, CUT, "0"),
            published(360, CUT, "940"),
            published(90, date!(2026 - 12 - 23), "9.2"),
        ]);

        let output = fakes.store_bank_rates().execute().await.unwrap();

        // Ten days before Bogotá's day, not UTC's.
        assert_eq!(fakes.bank_source.asked(), [date!(2026 - 12 - 12)]);
        let left_out = [
            (360, CUT, LeftOut::RateNotValid),
            (90, date!(2026 - 12 - 23), LeftOut::CutOutOfRange),
        ]
        .map(|(min_days, cut_date, reason)| LeftOutRate {
            institution: Institution::Bancolombia,
            product: cdt(min_days),
            cut_date,
            reason,
        });
        assert_eq!(
            (output.written, output.left_out.as_slice()),
            (1, &left_out[..])
        );
        let kept = bank_rate(Institution::Bancolombia, cdt(90), CUT, "9.1");
        assert_eq!(fakes.bank_rates.kept(), [kept]);
    }

    #[tokio::test]
    async fn it_tells_the_banks_that_had_no_row_in_its_days_whatever_the_others_rates() {
        let of = |institution, cut_date, rate| PublishedRate {
            institution,
            ..published(90, cut_date, rate)
        };
        let fakes = fakes_answering(vec![
            of(Institution::Bancolombia, CUT, "9.1"),
            of(Institution::Nu, CUT, "0"),
            of(Institution::Bbva, CUT, "940"),
            // The day before the first of the ten.
            of(Institution::LuloBank, date!(2026 - 12 - 11), "9.2"),
        ]);
        fakes.bank_source.reads([
            Institution::Bancolombia,
            Institution::Nu,
            Institution::Bbva,
            Institution::LuloBank,
            Institution::ScotiabankColpatria,
        ]);

        let output = fakes.store_bank_rates().execute().await.unwrap();

        assert_eq!(
            output.missing,
            [Institution::LuloBank, Institution::ScotiabankColpatria]
        );
        assert_eq!(output.written, 1);
    }

    #[tokio::test]
    async fn a_run_done_twice_writes_the_same_and_a_corrected_cut_its_new_rate() {
        let fakes = fakes_answering(vec![published(90, CUT, "9.1")]);
        for _ in 0..2 {
            fakes.store_bank_rates().execute().await.unwrap();
        }
        assert_eq!(fakes.bank_rates.kept().len(), 1);

        fakes.bank_source.answer(vec![published(90, CUT, "9.3")]);
        fakes.store_bank_rates().execute().await.unwrap();

        let corrected = bank_rate(Institution::Bancolombia, cdt(90), CUT, "9.3");
        assert_eq!(fakes.bank_rates.kept(), [corrected]);
    }

    #[tokio::test]
    async fn a_source_of_which_nothing_is_kept_fails() {
        for rates in [
            vec![],
            vec![published(90, CUT, "0")],
            vec![published(90, CUT, "940")],
            // The source stopped giving any.
            vec![PublishedRate {
                rate: None,
                ..published(90, CUT, "9.1")
            }],
        ] {
            let fakes = fakes_answering(rates);
            let result = fakes.store_bank_rates().execute().await;
            assert_code(result, IndicatorsError::BANK_RATES_FAILED);
        }
    }

    #[tokio::test]
    async fn it_fails_when_its_source_or_its_store_does() {
        let fakes = fakes_answering(vec![published(90, CUT, "9.1")]);
        fakes.bank_rates.outage.set(true);
        let result = fakes.store_bank_rates().execute().await;
        assert_code(result, IndicatorsError::UNAVAILABLE);

        fakes.bank_source.outage.set(true);
        let result = fakes.store_bank_rates().execute().await;
        assert_code(result, IndicatorsError::BANK_RATES_FAILED);
    }
}
