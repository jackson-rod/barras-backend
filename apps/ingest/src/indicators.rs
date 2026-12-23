//! The jobs of the official figures and of the banks' rates (BAR-39 plan, task 4): `indicators_oecd`
//! keeps DANE's inflation and unemployment as the OECD republishes them, and `bank_rates` what the
//! banks report to the Superintendencia Financiera. Each writes through indicators' use cases, by
//! natural keys, so a run done twice is harmless. No line names a figure or a rate.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_bootstrap::with_sources;
use barras_indicators::application::{StoreBankRates, StoreObservations};
use barras_indicators::domain::bank_rate::LeftOutRate;
use barras_indicators::domain::errors::IndicatorsError;
use barras_indicators::domain::observation::LeftOutMonth;
use barras_indicators::domain::series::Series;
use barras_indicators::ports::{BankRateSource, BankRateStore, ObservationStore, SeriesSource};
use barras_kernel::fixed_code::FixedCode as _;
use barras_kernel::{AppError as _, Clock, Institution};
use time::macros::time;
use tokio_util::sync::CancellationToken;

/// Keeps the months of each official figure, each day at 08:00 in Bogotá.
pub struct OfficialFigures {
    store: StoreObservations,
}

impl OfficialFigures {
    /// The job that reads `source` and keeps its months in `observations`, at the time `clock`
    /// gives.
    pub fn new(
        source: Arc<dyn SeriesSource>,
        observations: Arc<dyn ObservationStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            store: StoreObservations {
                source,
                observations,
                clock,
            },
        }
    }

    /// Stores one series and tells how it went.
    async fn store(&self, series: Series) -> Result<(), IndicatorsError> {
        let stored = self.store.execute(series).await.inspect_err(|error| {
            tracing::warn!(
                series = series.code(),
                code = error.code(),
                error = %with_sources(error),
                "an official figure was not stored"
            );
        })?;
        warn_left_out_months(series, &stored.left_out);
        tracing::info!(
            series = series.code(),
            months = stored.written,
            "an official figure was stored"
        );
        Ok(())
    }
}

#[async_trait]
impl Job for OfficialFigures {
    fn name(&self) -> &'static str {
        "indicators_oecd"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(08:00))
    }

    /// One fetch and one statement a series, which the runner's abort, 2 seconds after it cancels a
    /// run, leaves whole or undone. A series that fails stops no other, and the run then fails, so
    /// that its retry does them all again (R4).
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let mut first_failure = None;
        for &series in Series::ALL {
            if let Err(error) = self.store(series).await {
                first_failure.get_or_insert(error);
            }
        }
        match first_failure {
            // Whatever failed, the source or the store: the lines above say which.
            Some(error) => Err(JobError::with_source(IndicatorsError::SERIES_FAILED, error)),
            None => Ok(()),
        }
    }
}

/// One line for each reason, with how many months of the series it left out.
fn warn_left_out_months(series: Series, left_out: &[LeftOutMonth]) {
    let mut counts = BTreeMap::<_, usize>::new();
    for month in left_out {
        *counts.entry(month.reason.code()).or_default() += 1;
    }
    for (code, count) in counts {
        tracing::warn!(
            series = series.code(),
            code,
            count,
            "months of an official figure were left out"
        );
    }
}

/// The code of a bank the source gave no row of, a code of the log alone.
const BANK_MISSING: &str = "BANK_MISSING";

/// Keeps the rates of the cuts of the last 10 days, each day at 07:00 in Bogotá. No switch turns it
/// off, as none does the TRM's, whose source it shares.
pub struct BankRates {
    store: StoreBankRates,
}

impl BankRates {
    /// The job that reads `source` and keeps its rates in `rates`, at the time `clock` gives.
    pub fn new(
        source: Arc<dyn BankRateSource>,
        rates: Arc<dyn BankRateStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            store: StoreBankRates {
                source,
                rates,
                clock,
            },
        }
    }
}

#[async_trait]
impl Job for BankRates {
    fn name(&self) -> &'static str {
        "bank_rates"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(07:00))
    }

    /// One fetch and one statement, as a series'. A run of which nothing is kept fails, and its
    /// error, which the runner logs, counts what was left out by code.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let stored =
            self.store.execute().await.map_err(|error| {
                JobError::with_source(IndicatorsError::BANK_RATES_FAILED, error)
            })?;
        warn_left_out_rates(&stored.left_out);
        warn_missing_banks(&stored.missing);
        tracing::info!(rates = stored.written, "the bank rates were stored");
        Ok(())
    }
}

/// One line for each reason, with how many rates it left out and of which banks.
fn warn_left_out_rates(left_out: &[LeftOutRate]) {
    let mut reasons = BTreeMap::<_, (usize, BTreeSet<_>)>::new();
    for rate in left_out {
        let (count, institutions) = reasons.entry(rate.reason.code()).or_default();
        *count += 1;
        institutions.insert(rate.institution.code());
    }
    for (code, (count, institutions)) in reasons {
        let institutions = Vec::from_iter(institutions).join(",");
        tracing::warn!(code, count, institutions, "bank rates were left out");
    }
}

/// One line that names the banks without a row, or none.
fn warn_missing_banks(missing: &[Institution]) {
    if missing.is_empty() {
        return;
    }
    let codes: Vec<_> = missing.iter().map(|bank| bank.code()).collect();
    tracing::warn!(
        code = BANK_MISSING,
        institutions = codes.join(","),
        "banks had no row in the cuts read"
    );
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_indicators::domain::bank_rate::{BankProduct, PublishedRate};
    use barras_indicators::testing::{Fakes, published};
    use serde_json::{Value, json};
    use time::macros::{date, datetime};

    use super::*;
    use crate::tests::support::logged;

    fn figures(fakes: &Fakes) -> OfficialFigures {
        fakes.clock.set(datetime!(2026-12-23 13:00 UTC));
        OfficialFigures::new(
            fakes.series.clone(),
            fakes.observations.clone(),
            fakes.clock.clone(),
        )
    }

    fn bank_rates(fakes: &Fakes) -> BankRates {
        BankRates::new(
            fakes.bank_source.clone(),
            fakes.bank_rates.clone(),
            fakes.clock.clone(),
        )
    }

    /// The level and the fields of each line.
    fn told(lines: &[Value]) -> Vec<Value> {
        let told = |line: &Value| json!([line["level"], line["fields"]]);
        lines.iter().map(told).collect()
    }

    #[test]
    fn the_rates_run_each_day_at_7_and_the_figures_at_8_in_bogota_with_the_standard_policy() {
        let fakes = Fakes::default();
        let (rates, figures) = (bank_rates(&fakes), figures(&fakes));

        let jobs: [&dyn Job; 2] = [&rates, &figures];
        assert_eq!(
            jobs.map(|job| (job.name(), job.schedule())),
            [
                ("bank_rates", Schedule::Daily(time!(07:00))),
                ("indicators_oecd", Schedule::Daily(time!(08:00))),
            ]
        );
        for job in jobs {
            assert_eq!(job.retry_policy(), RetryPolicy::STANDARD);
            assert_eq!(job.deadline(), STANDARD_DEADLINE);
        }
    }

    #[tokio::test]
    async fn a_series_that_fails_stops_not_the_other_and_fails_the_run() {
        for (failing, other) in [
            (Series::Inflation, Series::Unemployment),
            (Series::Unemployment, Series::Inflation),
        ] {
            let fakes = Fakes::default();
            fakes.series.answer(other, [published("2026-11", "6.62")]);
            fakes.series.fail(failing);

            let job = figures(&fakes);
            let (run, _, lines) = logged(job.run(CancellationToken::new())).await;

            assert_eq!(run.unwrap_err().code(), "INDICATORS_FAILED");
            assert_eq!(fakes.observations.kept(other).len(), 1);
            let mut expected = vec![
                json!(["WARN", {
                    "message": "an official figure was not stored",
                    "series": failing.code(),
                    "code": "INDICATORS_FAILED",
                    "error": "the source of the official figures failed: the fake is down",
                }]),
                json!(["INFO", {
                    "message": "an official figure was stored",
                    "series": other.code(),
                    "months": 1,
                }]),
            ];
            if other == Series::Inflation {
                expected.reverse();
            }
            assert_eq!(told(&lines), expected);
        }
    }

    #[tokio::test]
    async fn months_left_out_for_one_reason_are_one_line() {
        let fakes = Fakes::default();
        for &series in Series::ALL {
            fakes.series.answer(series, [published("2026-11", "6.62")]);
        }
        fakes.series.answer(
            Series::Inflation,
            [
                published("2026-11", "6.62"),
                published("2026-Q3", "6.62"),
                published("2026-Q4", "6.62"),
                published("2027-01", "6.62"),
            ],
        );

        let job = figures(&fakes);
        let (run, _, lines) = logged(job.run(CancellationToken::new())).await;

        run.unwrap();
        let left_out = |code, count| {
            json!(["WARN", {
                "message": "months of an official figure were left out",
                "series": "inflation",
                "code": code,
                "count": count,
            }])
        };
        assert_eq!(
            told(&lines)[..2],
            [
                left_out("PERIOD_NOT_A_MONTH", 2),
                left_out("PERIOD_OUT_OF_RANGE", 1)
            ]
        );
    }

    #[tokio::test]
    async fn rates_left_out_for_one_reason_are_one_line_that_names_their_banks() {
        let fakes = Fakes::default();
        fakes.clock.set(datetime!(2026-12-23 12:00 UTC));
        let rate = |institution, rate: u32| PublishedRate {
            institution,
            product: BankProduct::Savings,
            cut_date: date!(2026 - 12 - 21),
            rate: Some(rate.into()),
        };
        fakes.bank_source.answer(vec![
            rate(Institution::Nu, 940),
            rate(Institution::Bbva, 940),
            rate(Institution::Nu, 941),
            rate(Institution::Nequi, 8),
        ]);

        let job = bank_rates(&fakes);
        let (run, _, lines) = logged(job.run(CancellationToken::new())).await;

        run.unwrap();
        assert_eq!(
            told(&lines),
            [
                json!(["WARN", {
                    "message": "bank rates were left out",
                    "code": "RATE_NOT_VALID",
                    "count": 3,
                    "institutions": "bbva,nu",
                }]),
                json!(["INFO", { "message": "the bank rates were stored", "rates": 1 }]),
            ]
        );
    }

    #[tokio::test]
    async fn the_banks_without_a_row_are_one_line_and_fail_nothing() {
        let fakes = Fakes::default();
        fakes.clock.set(datetime!(2026-12-23 12:00 UTC));
        fakes.bank_source.reads([
            Institution::Davivienda,
            Institution::Nequi,
            Institution::Bbva,
        ]);
        fakes.bank_source.answer(vec![PublishedRate {
            institution: Institution::Nequi,
            product: BankProduct::Savings,
            cut_date: date!(2026 - 12 - 21),
            rate: Some(8.into()),
        }]);

        let job = bank_rates(&fakes);
        let (run, _, lines) = logged(job.run(CancellationToken::new())).await;

        run.unwrap();
        assert_eq!(
            told(&lines),
            [
                json!(["WARN", {
                    "message": "banks had no row in the cuts read",
                    "code": "BANK_MISSING",
                    "institutions": "davivienda,bbva",
                }]),
                json!(["INFO", { "message": "the bank rates were stored", "rates": 1 }]),
            ]
        );
    }

    #[tokio::test]
    async fn a_store_that_is_down_fails_either_run_by_its_own_code_and_keeps_why() {
        let fakes = Fakes::default();
        for &series in Series::ALL {
            fakes.series.answer(series, [published("2026-11", "6.62")]);
        }
        fakes.observations.outage.set(true);
        fakes.bank_rates.outage.set(true);
        fakes.bank_source.answer(vec![PublishedRate {
            institution: Institution::Nu,
            product: BankProduct::Savings,
            cut_date: date!(2026 - 12 - 21),
            rate: Some(8.into()),
        }]);
        for (job, code) in [
            (&figures(&fakes) as &dyn Job, "INDICATORS_FAILED"),
            (&bank_rates(&fakes), "BANK_RATES_FAILED"),
        ] {
            // Logged, though no line is read: a run without a subscriber can turn its line off for
            // the test beside it that reads one.
            let (run, _, _) = logged(job.run(CancellationToken::new())).await;

            let error = run.unwrap_err();
            assert_eq!(error.code(), code);
            let kept = error.source().unwrap().downcast_ref::<IndicatorsError>();
            assert_eq!(kept.unwrap().code(), "INDICATORS_UNAVAILABLE");
        }
    }
}
