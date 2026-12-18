//! `StoreTrm`: the dollar's rate of every day the TRM's latest periods cover (BAR-21 plan R7, S5).

use std::sync::Arc;

use barras_kernel::{Clock, bogota_date};

use crate::domain::errors::IndicatorsError;
use crate::domain::trm::{self, LeftOutPeriod, TrmDays, TrmPeriod};
use crate::ports::RateStore;

/// The periods of the TRM's source, as given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreTrmInput {
    pub periods: Vec<TrmPeriod>,
}

/// How many days were written, and the periods left out, in the order given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreTrmOutput {
    pub days_written: usize,
    pub left_out: Vec<LeftOutPeriod>,
}

/// Writes the dollar's rate of every day a valid period covers, so that one run repairs a day an
/// earlier run missed. Without a valid period over the run's Bogotá day it writes nothing, and
/// answers the periods left out inside its error.
pub struct StoreTrm {
    pub rates: Arc<dyn RateStore>,
    pub clock: Arc<dyn Clock>,
}

impl StoreTrm {
    pub async fn execute(&self, input: StoreTrmInput) -> Result<StoreTrmOutput, IndicatorsError> {
        let now = self.clock.now();
        let run_day = bogota_date(now);
        let TrmDays { rates, left_out } = trm::days(&input.periods, run_day);
        if !rates.iter().any(|rate| rate.valid_on == run_day) {
            return Err(IndicatorsError::TrmNotPublished { left_out });
        }
        self.rates.upsert(&rates, now).await?;
        Ok(StoreTrmOutput {
            days_written: rates.len(),
            left_out,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::OffsetDateTime;
    use time::macros::{date, datetime};

    use super::*;
    use crate::application::tests::{assert_unavailable, usd};
    use crate::domain::left_out::LeftOut;
    use crate::domain::rate::tests::decimal;
    use crate::testing::{Fakes, Upsert};

    fn period(first_day: time::Date, last_day: time::Date, value: &str) -> TrmPeriod {
        TrmPeriod {
            first_day,
            last_day,
            value: decimal(value),
        }
    }

    fn fakes_at(now: OffsetDateTime) -> Fakes {
        let fakes = Fakes::default();
        fakes.clock.set(now);
        fakes
    }

    async fn store(
        fakes: &Fakes,
        periods: Vec<TrmPeriod>,
    ) -> Result<StoreTrmOutput, IndicatorsError> {
        fakes.store_trm().execute(StoreTrmInput { periods }).await
    }

    #[tokio::test]
    async fn writes_every_valid_day_the_runs_included_and_answers_what_it_left_out() {
        let fakes = fakes_at(datetime!(2026-12-18 11:00 UTC));
        let periods = vec![
            period(date!(2026 - 12 - 18), date!(2026 - 12 - 18), "3459.43"),
            period(date!(2026 - 12 - 10), date!(2026 - 12 - 09), "3400.00"),
            period(date!(2026 - 11 - 14), date!(2026 - 11 - 17), "3502.17"),
            period(date!(2026 - 12 - 11), date!(2026 - 12 - 11), "0"),
        ];

        let output = store(&fakes, periods).await.unwrap();

        let written = vec![
            usd(date!(2026 - 11 - 14), "3502.17"),
            usd(date!(2026 - 11 - 15), "3502.17"),
            usd(date!(2026 - 11 - 16), "3502.17"),
            usd(date!(2026 - 11 - 17), "3502.17"),
            usd(date!(2026 - 12 - 18), "3459.43"),
        ];
        let left_out = vec![
            LeftOutPeriod {
                first_day: date!(2026 - 12 - 10),
                reason: LeftOut::PeriodReversed,
            },
            LeftOutPeriod {
                first_day: date!(2026 - 12 - 11),
                reason: LeftOut::RateNotValid,
            },
        ];
        assert_eq!(
            output,
            StoreTrmOutput {
                days_written: 5,
                left_out
            }
        );
        let upsert = Upsert {
            rates: written,
            fetched_at: fakes.clock.now(),
        };
        assert_eq!(fakes.store.upserts(), [upsert]);
    }

    #[tokio::test]
    async fn without_a_period_over_the_runs_day_it_writes_nothing() {
        let fakes = fakes_at(datetime!(2026-12-18 11:00 UTC));
        let periods = vec![
            period(date!(2026 - 12 - 17), date!(2026 - 12 - 17), "3461.02"),
            period(date!(2026 - 12 - 18), date!(2026 - 12 - 18), "0"),
        ];

        let error = store(&fakes, periods).await.unwrap_err();

        assert_eq!(error.code(), IndicatorsError::TRM_NOT_PUBLISHED);
        assert_eq!(fakes.store.upserts(), []);
    }

    #[tokio::test]
    async fn trm_not_published_carries_the_periods_left_out() {
        // The run's day has a period, and it is left out: the job logs it before it fails.
        let fakes = fakes_at(datetime!(2026-12-18 11:00 UTC));
        let periods = vec![
            period(date!(2026 - 12 - 18), date!(2026 - 12 - 18), "0"),
            period(date!(2026 - 12 - 17), date!(2026 - 12 - 16), "3461.02"),
        ];

        let error = store(&fakes, periods).await.unwrap_err();

        assert_eq!(error.code(), IndicatorsError::TRM_NOT_PUBLISHED);
        let IndicatorsError::TrmNotPublished { left_out } = error else {
            panic!("the code is TRM_NOT_PUBLISHED");
        };
        assert_eq!(
            left_out,
            [
                LeftOutPeriod {
                    first_day: date!(2026 - 12 - 18),
                    reason: LeftOut::RateNotValid,
                },
                LeftOutPeriod {
                    first_day: date!(2026 - 12 - 17),
                    reason: LeftOut::PeriodReversed,
                },
            ]
        );
    }

    #[tokio::test]
    async fn the_runs_day_is_bogotas() {
        // 04:30 UTC is 23:30 of the day before in Bogotá.
        let fakes = fakes_at(datetime!(2026-12-18 04:30 UTC));
        let the_day_before = period(date!(2026 - 12 - 17), date!(2026 - 12 - 17), "3461.02");
        let the_utc_day = period(date!(2026 - 12 - 18), date!(2026 - 12 - 18), "3459.43");

        let error = store(&fakes, vec![the_utc_day]).await.unwrap_err();
        assert_eq!(error.code(), IndicatorsError::TRM_NOT_PUBLISHED);

        let output = store(&fakes, vec![the_day_before]).await.unwrap();
        assert_eq!(output.days_written, 1);
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = fakes_at(datetime!(2026-12-18 11:00 UTC));
        fakes.store.outage.set(true);
        let periods = vec![period(
            date!(2026 - 12 - 18),
            date!(2026 - 12 - 18),
            "3459.43",
        )];

        assert_unavailable(store(&fakes, periods).await);
    }
}
