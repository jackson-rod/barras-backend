//! `StoreObservations`: a run of the official figures (BAR-39 plan R2 to R4).

use std::sync::Arc;

use barras_kernel::{Clock, bogota_date};

use super::nothing_kept::NothingKept;
use crate::domain::errors::IndicatorsError;
use crate::domain::observation::{LeftOutMonth, Observation};
use crate::domain::period::Period;
use crate::domain::series::Series;
use crate::ports::{ObservationStore, SeriesSource};

/// How many months were written, and those left out, in the order the source gave them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMonths {
    pub written: usize,
    pub left_out: Vec<LeftOutMonth>,
}

/// Reads a series' months since January 2010 and writes them, so that a month DANE revised takes its
/// new value and one an earlier answer lacked is kept (R3). Done twice, it changes nothing.
pub struct StoreObservations {
    pub source: Arc<dyn SeriesSource>,
    pub observations: Arc<dyn ObservationStore>,
    pub clock: Arc<dyn Clock>,
}

impl StoreObservations {
    /// One series alone, so that a caller that wants them all goes on past one that fails (R4).
    pub async fn execute(&self, series: Series) -> Result<StoredMonths, IndicatorsError> {
        let now = self.clock.now();
        // No official month exists before it ends.
        let last_month = Period::containing(bogota_date(now)).back(1);
        let from = Period::EARLIEST;
        let mut observations = Vec::new();
        let mut left_out = Vec::new();
        for month in self.source.months(series, from).await? {
            match Observation::read(&month, from, last_month) {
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
    async fn every_run_reads_from_2010_so_that_the_next_mends_a_short_first_answer() {
        let fakes = fakes();
        fakes
            .store_observations()
            .execute(Series::Inflation)
            .await
            .unwrap();
        let whole = [published("2010-01", "2.1"), published("2026-09", "6.1")];
        fakes.series.answer(Series::Inflation, whole);

        let stored = fakes.store_observations().execute(Series::Inflation).await;

        assert_eq!(stored.unwrap().written, 2);
        assert_eq!(
            fakes.observations.kept(Series::Inflation),
            [
                (observation("2026-09", "6.10"), NOW),
                (observation("2010-01", "2.10"), NOW)
            ]
        );
        let whole_history = (Series::Inflation, Period::EARLIEST);
        assert_eq!(fakes.series.asked(), [whole_history; 2]);
    }

    #[tokio::test]
    async fn a_month_is_kept_once_it_has_ended_in_bogota() {
        // The last second of October there, then the first of November.
        for (now, kept) in [
            (datetime!(2026-11-01 04:59:59 UTC), vec!["2026-09"]),
            (datetime!(2026-11-01 05:00 UTC), vec!["2026-10", "2026-09"]),
        ] {
            let fakes = fakes();
            fakes.clock.set(now);
            let months = ["2026-09", "2026-10", "2026-11"].map(|month| published(month, "6.1"));
            fakes.series.answer(Series::Inflation, months);

            let stored = fakes.store_observations().execute(Series::Inflation).await;

            let left_out = stored.unwrap().left_out;
            assert_eq!(left_out.len(), 3 - kept.len());
            let reasons = left_out.iter().map(|month| month.reason);
            assert!(reasons.eq(vec![LeftOut::PeriodOutOfRange; left_out.len()]));
            let written = fakes.observations.kept(Series::Inflation);
            let written: Vec<_> = written.iter().map(|(one, _)| one.period).collect();
            assert_eq!(written, kept.into_iter().map(period).collect::<Vec<_>>());
        }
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
                published("2026-09", "6.3"),
                published("2026-Q3", "6.2"),
                published("2026-10", "6.6"),
                published("2026-08", "6.0171"),
            ],
        );

        let stored = fakes.store_observations().execute(Series::Inflation).await;

        let left_out = [
            (None, LeftOut::PeriodNotAMonth),
            (Some(period("2026-10")), LeftOut::PeriodOutOfRange),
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
                (observation("2026-09", "6.30"), NOW),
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
    async fn without_its_store_it_is_unavailable() {
        let fakes = fakes();
        fakes.observations.outage.set(true);

        let stored = fakes.store_observations().execute(Series::Inflation).await;

        assert_unavailable(stored);
    }
}
