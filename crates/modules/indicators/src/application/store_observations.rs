//! `StoreObservations`: a run of the official figures (BAR-39 plan R2 to R4).

use std::sync::Arc;

use barras_kernel::{Clock, bogota_date};

use super::nothing_kept::NothingKept;
use crate::domain::errors::IndicatorsError;
use crate::domain::observation::{LeftOutMonth, Observation};
use crate::domain::period::Period;
use crate::domain::series::Series;
use crate::ports::{ObservationStore, SeriesSource};

/// How many months before the run's a series is read again, since DANE revises.
const MONTHS_BACK: u16 = 24;

/// How many months were written, and those left out, in the order the source gave them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMonths {
    pub written: usize,
    pub left_out: Vec<LeftOutMonth>,
}

/// Reads a series' last 24 months, or its months since January 2010 while none is kept, and writes
/// them. Done twice, it changes nothing.
pub struct StoreObservations {
    pub source: Arc<dyn SeriesSource>,
    pub observations: Arc<dyn ObservationStore>,
    pub clock: Arc<dyn Clock>,
}

impl StoreObservations {
    /// One series alone, so that a caller that wants them all goes on past one that fails (R4).
    pub async fn execute(&self, series: Series) -> Result<StoredMonths, IndicatorsError> {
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
    use time::OffsetDateTime;
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::{assert_code, assert_unavailable};
    use crate::domain::left_out::LeftOut;
    use crate::domain::period::tests::period;
    use crate::testing::{Fakes, observation, published};

    /// The evening of 31 October in Bogotá, already November in UTC.
    const NOW: OffsetDateTime = datetime!(2026-11-01 02:00 UTC);

    fn fakes() -> Fakes {
        let fakes = Fakes::default();
        fakes.clock.set(NOW);
        fakes
            .series
            .answer(Series::Inflation, [published("2026-09", "6.1")]);
        fakes
    }

    #[tokio::test]
    async fn a_first_run_reads_from_2010_and_the_next_24_months_back_from_bogotas_month() {
        let fakes = fakes();
        // The other series' months say nothing of this one's.
        fakes
            .observations
            .hold(Series::Unemployment, &[observation("2026-08", "9.36")]);

        for _ in 0..2 {
            let stored = fakes.store_observations().execute(Series::Inflation).await;
            assert_eq!(stored.unwrap().written, 1);
        }

        assert_eq!(
            fakes.series.asked(),
            [
                (Series::Inflation, Period::EARLIEST),
                (Series::Inflation, period("2024-10")),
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

        let stored = fakes.store_observations().execute(Series::Inflation).await;

        let left_out = [
            (None, LeftOut::PeriodNotAMonth),
            (Some(period("2026-11")), LeftOut::PeriodOutOfRange),
        ]
        .map(|(period, reason)| LeftOutMonth { period, reason });
        assert_eq!(
            stored.unwrap(),
            StoredMonths {
                written: 2,
                left_out: left_out.to_vec()
            }
        );
        // The month kept already takes its new value.
        assert_eq!(
            fakes.observations.kept(Series::Inflation),
            [
                (observation("2026-10", "6.30"), NOW),
                (observation("2026-08", "6.02"), NOW)
            ]
        );
        assert_eq!(fakes.observations.kept(Series::Unemployment), []);
    }

    #[tokio::test]
    async fn a_source_that_fails_or_of_which_no_month_is_kept_fails_and_writes_nothing() {
        let failing = fakes();
        failing.series.fail(Series::Inflation);
        let none = fakes();
        none.series.answer(Series::Inflation, []);
        let unread = fakes();
        unread
            .series
            .answer(Series::Inflation, [published("2026-Q3", "6.2")]);

        for fakes in [failing, none, unread] {
            let stored = fakes.store_observations().execute(Series::Inflation).await;
            assert_code(stored, IndicatorsError::SERIES_FAILED);
            assert_eq!(fakes.observations.kept(Series::Inflation), []);
        }
    }

    #[tokio::test]
    async fn without_its_store_it_asks_the_source_for_nothing() {
        let fakes = fakes();
        fakes.observations.outage.set(true);

        let stored = fakes.store_observations().execute(Series::Inflation).await;

        assert_unavailable(stored);
        assert_eq!(fakes.series.asked(), []);
    }
}
