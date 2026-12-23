//! `StoreObservations`: a run of the official figures (BAR-39 plan R2 to R4).

use std::sync::Arc;

use barras_kernel::fixed_code::FixedCode as _;
use barras_kernel::{Clock, bogota_date};

use super::nothing_kept::NothingKept;
use crate::domain::errors::IndicatorsError;
use crate::domain::observation::{LeftOutMonth, Observation};
use crate::domain::period::Period;
use crate::domain::series::Series;
use crate::ports::{ObservationStore, SeriesSource};

/// How many months before the run's a series is read again, since DANE revises.
const MONTHS_BACK: u16 = 24;

/// What a run did with one series.
#[derive(Debug)]
pub struct SeriesRun {
    pub series: Series,
    pub outcome: Result<StoredMonths, IndicatorsError>,
}

/// How many months were written, and those left out, in the order the source gave them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMonths {
    pub written: usize,
    pub left_out: Vec<LeftOutMonth>,
}

/// Reads each series' last 24 months, or its months since January 2010 while none is kept, and
/// writes them. Each series is read and written alone, so that one that fails does not stop the
/// other. Done twice, it changes nothing.
pub struct StoreObservations {
    pub source: Arc<dyn SeriesSource>,
    pub observations: Arc<dyn ObservationStore>,
    pub clock: Arc<dyn Clock>,
}

impl StoreObservations {
    /// What the run did with every series, in the order of `Series::ALL`: the caller fails its run
    /// when any failed, once it has told of them all.
    pub async fn execute(&self) -> Vec<SeriesRun> {
        let mut runs = Vec::with_capacity(Series::ALL.len());
        for &series in Series::ALL {
            let outcome = self.store(series).await;
            runs.push(SeriesRun { series, outcome });
        }
        runs
    }

    async fn store(&self, series: Series) -> Result<StoredMonths, IndicatorsError> {
        let now = self.clock.now();
        let this_month = Period::containing(bogota_date(now));
        let from = if self.observations.holds(series).await? {
            this_month.back(MONTHS_BACK)
        } else {
            Period::EARLIEST
        };
        let mut observations = Vec::new();
        let mut left_out = Vec::new();
        for month in self.source.months(series, from).await? {
            match Observation::read(&month, from, this_month) {
                Ok(observation) => observations.push(observation),
                Err(month) => left_out.push(month),
            }
        }
        if observations.is_empty() {
            let reasons = left_out.iter().map(|month| month.reason);
            return Err(IndicatorsError::SeriesFailed(NothingKept::cause(reasons)));
        }
        self.observations.upsert(series, &observations, now).await?;
        Ok(StoredMonths {
            written: observations.len(),
            left_out,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::OffsetDateTime;
    use time::macros::datetime;

    use super::*;
    use crate::domain::left_out::LeftOut;
    use crate::domain::period::tests::period;
    use crate::testing::{Fakes, observation, published};

    /// The evening of 31 October in Bogotá, already November in UTC.
    const NOW: OffsetDateTime = datetime!(2026-11-01 02:00 UTC);

    fn fakes() -> Fakes {
        let fakes = Fakes::default();
        fakes.clock.set(NOW);
        for &series in Series::ALL {
            fakes.series.answer(series, [published("2026-09", "6.1")]);
        }
        fakes
    }

    #[tokio::test]
    async fn a_first_run_reads_from_2010_and_the_next_24_months_back_from_bogotas_month() {
        let fakes = fakes();

        for _ in 0..2 {
            for run in fakes.store_observations().execute().await {
                assert_eq!(run.outcome.unwrap().written, 1, "{:?}", run.series);
            }
        }

        let (first, later) = (Period::EARLIEST, period("2024-10"));
        assert_eq!(
            fakes.series.asked(),
            [
                (Series::Inflation, first),
                (Series::Unemployment, first),
                (Series::Inflation, later),
                (Series::Unemployment, later),
            ]
        );
    }

    #[tokio::test]
    async fn it_writes_the_months_it_can_read_and_answers_the_others() {
        let fakes = fakes();
        fakes
            .observations
            .hold(Series::Inflation, &[observation("2026-08", "5.9")]);
        fakes.series.answer(
            Series::Inflation,
            [
                published("2026-10", "6.3"),
                published("2026-Q3", "6.2"),
                published("2026-11", "6.6"),
                published("2026-08", "6.0171"),
            ],
        );

        let runs = fakes.store_observations().execute().await;

        let stored = runs[0].outcome.as_ref().unwrap();
        let left_out = [
            (None, LeftOut::PeriodNotAMonth),
            (Some(period("2026-11")), LeftOut::PeriodOutOfRange),
        ]
        .map(|(period, reason)| LeftOutMonth { period, reason });
        assert_eq!(
            (stored.written, stored.left_out.as_slice()),
            (2, &left_out[..])
        );
        // The month kept already takes its new value.
        assert_eq!(
            fakes.observations.kept(Series::Inflation),
            [
                (observation("2026-10", "6.30"), NOW),
                (observation("2026-08", "6.02"), NOW)
            ]
        );
    }

    #[tokio::test]
    async fn a_series_that_fails_stops_not_the_other() {
        for failing in [Series::Inflation, Series::Unemployment] {
            let fakes = fakes();
            fakes.series.fail(failing);

            for run in fakes.store_observations().execute().await {
                let code = run.outcome.as_ref().err().map(AppError::code);
                let expected = (run.series == failing).then_some("INDICATORS_FAILED");
                assert_eq!(code, expected);
                let kept = fakes.observations.kept(run.series).len();
                assert_eq!(kept, usize::from(run.series != failing));
            }
        }
    }

    #[tokio::test]
    async fn a_source_of_which_no_month_is_kept_fails_and_writes_nothing() {
        for months in [vec![], vec![published("2026-Q3", "6.2")]] {
            let fakes = fakes();
            fakes.series.answer(Series::Inflation, months);

            let runs = fakes.store_observations().execute().await;

            let error = runs[0].outcome.as_ref().unwrap_err();
            assert_eq!(error.code(), IndicatorsError::SERIES_FAILED);
            assert_eq!(fakes.observations.kept(Series::Inflation), []);
        }
    }

    #[tokio::test]
    async fn without_its_store_it_asks_the_source_for_nothing() {
        let fakes = fakes();
        fakes.observations.outage.set(true);

        for run in fakes.store_observations().execute().await {
            let error = run.outcome.unwrap_err();
            assert_eq!(error.code(), IndicatorsError::UNAVAILABLE);
        }
        assert_eq!(fakes.series.asked(), []);
    }
}
