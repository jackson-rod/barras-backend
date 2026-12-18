//! `StoreCrossedRates`: each currency of `CROSSED`, crossed with the TRM of the run's day (BAR-21
//! plan R4, R5, R6, S5).

use std::sync::Arc;

use barras_kernel::{Clock, Currency, bogota_date};
use time::{Duration, OffsetDateTime};

use crate::domain::cross::{self, Crossed, LeftOutCurrency, UnitsPerDollar};
use crate::domain::errors::IndicatorsError;
use crate::domain::rate::Rate;
use crate::ports::RateStore;

/// The oldest a pairs' document may be at the run: the source updates once a day, so a document
/// older than a day and a half is one the source has stopped updating (R6).
pub const PAIRS_MAX_AGE: Duration = Duration::hours(36);

/// The most a pairs' document may be dated after the run: a margin for the clocks of the source
/// and of the run, past which the date is a mistake of the source.
pub const PAIRS_MAX_AHEAD: Duration = Duration::minutes(5);

/// The pairs' document: the time it was last updated, and the units of each currency a dollar
/// buys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreCrossedRatesInput {
    pub updated_at: OffsetDateTime,
    pub pairs: Vec<UnitsPerDollar>,
}

/// The rates written, and the currencies left out, each in the order of `CROSSED`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreCrossedRatesOutput {
    pub rates: Vec<Rate>,
    pub left_out: Vec<LeftOutCurrency>,
}

/// Writes the rate of each currency of `CROSSED` on the run's Bogotá day, crossed with that
/// day's TRM. A stale document, one dated ahead of the run, or a day without its TRM, writes
/// nothing.
pub struct StoreCrossedRates {
    pub rates: Arc<dyn RateStore>,
    pub clock: Arc<dyn Clock>,
}

impl StoreCrossedRates {
    pub async fn execute(
        &self,
        input: StoreCrossedRatesInput,
    ) -> Result<StoreCrossedRatesOutput, IndicatorsError> {
        let now = self.clock.now();
        if now - input.updated_at > PAIRS_MAX_AGE {
            return Err(IndicatorsError::PairsStale);
        }
        if input.updated_at - now > PAIRS_MAX_AHEAD {
            return Err(IndicatorsError::PairsDatedAhead);
        }
        let run_day = bogota_date(now);
        // Only the TRM of the run's day: an older one would price the day at a rate it never had.
        let trm = self
            .rates
            .rate_on(Currency::USD, run_day)
            .await?
            .ok_or(IndicatorsError::TrmMissing)?;
        let Crossed { rates, left_out } = cross::rates(run_day, trm.cop_per_unit, &input.pairs);
        if !rates.is_empty() {
            self.rates.upsert(&rates, now).await?;
        }
        Ok(StoreCrossedRatesOutput { rates, left_out })
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use barras_kernel::{AppError, Currency};
    use time::Date;
    use time::macros::{date, datetime};

    use super::*;
    use crate::application::tests::{assert_unavailable, usd};
    use crate::domain::in_force::RateInForce;
    use crate::domain::left_out::LeftOut;
    use crate::domain::rate::RateSource;
    use crate::domain::rate::tests::{decimal, rate};
    use crate::testing::{FakeRateStore, Fakes, Upsert};

    // 06:30 in Bogotá, when the job runs.
    const RUN: OffsetDateTime = datetime!(2026-12-18 11:30 UTC);
    // 19:02 in Bogotá of the day before, when the source last updated.
    const UPDATED: OffsetDateTime = datetime!(2026-12-18 00:02 UTC);

    fn pair(currency: Currency, units: &str) -> UnitsPerDollar {
        UnitsPerDollar {
            currency,
            units: decimal(units),
        }
    }

    fn the_spikes_pairs() -> Vec<UnitsPerDollar> {
        vec![
            pair(Currency::EUR, "0.93337"),
            pair(Currency::VES, "940.7704"),
            pair(Currency::COP, "3459.43"),
        ]
    }

    fn crossed(currency: Currency, valid_on: Date, value: &str) -> Rate {
        Rate {
            currency,
            valid_on,
            cop_per_unit: rate(value),
            source: RateSource::OpenErApi,
        }
    }

    fn fakes_at(now: OffsetDateTime) -> Fakes {
        let fakes = Fakes::default();
        fakes.clock.set(now);
        fakes
    }

    async fn store(
        fakes: &Fakes,
        updated_at: OffsetDateTime,
        pairs: Vec<UnitsPerDollar>,
    ) -> Result<StoreCrossedRatesOutput, IndicatorsError> {
        let input = StoreCrossedRatesInput { updated_at, pairs };
        fakes.store_crossed_rates().execute(input).await
    }

    #[tokio::test]
    async fn crosses_with_the_usd_row_of_its_day_and_writes_eur_and_ves() {
        // 02:00 UTC is 21:00 of the day before in Bogotá: the run's day is the 18th, not the 19th.
        let fakes = fakes_at(datetime!(2026-12-19 02:00 UTC));
        fakes.store.hold(&[
            usd(date!(2026 - 12 - 18), "3459.43"),
            usd(date!(2026 - 12 - 19), "3500.00"),
        ]);

        let output = store(&fakes, UPDATED, the_spikes_pairs()).await.unwrap();

        let rates = vec![
            crossed(Currency::EUR, date!(2026 - 12 - 18), "3706.386535"),
            crossed(Currency::VES, date!(2026 - 12 - 18), "3.677231"),
        ];
        assert_eq!(
            output,
            StoreCrossedRatesOutput {
                rates: rates.clone(),
                left_out: vec![]
            }
        );
        let upsert = Upsert {
            rates,
            fetched_at: fakes.clock.now(),
        };
        assert_eq!(fakes.store.upserts(), [upsert]);
    }

    #[tokio::test]
    async fn a_document_36_hours_old_is_taken_and_one_a_second_older_is_stale() {
        let fakes = fakes_at(RUN);

        // No TRM is held yet: the age is judged before the store is read.
        let stale = RUN - PAIRS_MAX_AGE - Duration::SECOND;
        let error = store(&fakes, stale, the_spikes_pairs()).await.unwrap_err();
        assert!(matches!(error, IndicatorsError::PairsStale));
        assert_eq!(fakes.store.upserts(), []);

        fakes.store.hold(&[usd(date!(2026 - 12 - 18), "3459.43")]);
        let output = store(&fakes, RUN - PAIRS_MAX_AGE, the_spikes_pairs())
            .await
            .unwrap();
        assert_eq!(output.rates.len(), 2);
    }

    #[tokio::test]
    async fn a_document_dated_5_minutes_ahead_is_taken_and_one_a_second_later_is_refused() {
        let fakes = fakes_at(RUN);

        // No TRM is held yet: the date is judged before the store is read.
        let ahead = RUN + PAIRS_MAX_AHEAD + Duration::SECOND;
        let error = store(&fakes, ahead, the_spikes_pairs()).await.unwrap_err();
        assert_eq!(error.code(), IndicatorsError::PAIRS_DATED_AHEAD);
        assert_eq!(fakes.store.upserts(), []);

        fakes.store.hold(&[usd(date!(2026 - 12 - 18), "3459.43")]);
        let output = store(&fakes, RUN + PAIRS_MAX_AHEAD, the_spikes_pairs())
            .await
            .unwrap();
        assert_eq!(output.rates.len(), 2);
    }

    #[tokio::test]
    async fn no_usd_row_of_its_day_is_trm_missing_though_an_older_one_exists() {
        let fakes = fakes_at(RUN);
        fakes.store.hold(&[usd(date!(2026 - 12 - 17), "3461.02")]);

        let error = store(&fakes, UPDATED, the_spikes_pairs())
            .await
            .unwrap_err();

        assert!(matches!(error, IndicatorsError::TrmMissing));
        assert_eq!(fakes.store.upserts(), []);
    }

    #[tokio::test]
    async fn with_every_currency_left_out_it_writes_nothing_and_succeeds() {
        let fakes = fakes_at(RUN);
        fakes.store.hold(&[usd(date!(2026 - 12 - 18), "3459.43")]);
        let pairs = vec![pair(Currency::EUR, "0")];

        let output = store(&fakes, UPDATED, pairs).await.unwrap();

        let left_out = vec![
            LeftOutCurrency {
                currency: Currency::EUR,
                reason: LeftOut::RateNotValid,
            },
            LeftOutCurrency {
                currency: Currency::VES,
                reason: LeftOut::PairMissing,
            },
        ];
        assert_eq!(
            output,
            StoreCrossedRatesOutput {
                rates: vec![],
                left_out
            }
        );
        assert_eq!(fakes.store.upserts(), []);
    }

    #[tokio::test]
    async fn the_read_failing_is_unavailable() {
        let fakes = fakes_at(RUN);
        fakes.store.outage.set(true);

        assert_unavailable(store(&fakes, UPDATED, the_spikes_pairs()).await);
    }

    /// The fake's rows, read as they are, under a store whose every write fails.
    struct WritesFail(FakeRateStore);

    #[async_trait]
    impl RateStore for WritesFail {
        async fn upsert(&self, _: &[Rate], _: OffsetDateTime) -> Result<(), IndicatorsError> {
            Err(IndicatorsError::Unavailable(Box::new(
                std::io::Error::other("the write failed"),
            )))
        }

        async fn rate_on(
            &self,
            currency: Currency,
            day: Date,
        ) -> Result<Option<Rate>, IndicatorsError> {
            self.0.rate_on(currency, day).await
        }

        async fn in_force(
            &self,
            days: &[Date],
            currencies: &[Currency],
        ) -> Result<Vec<RateInForce>, IndicatorsError> {
            self.0.in_force(days, currencies).await
        }
    }

    #[tokio::test]
    async fn the_write_failing_is_unavailable() {
        let fakes = fakes_at(RUN);
        let store = FakeRateStore::default();
        store.hold(&[usd(date!(2026 - 12 - 18), "3459.43")]);
        let use_case = StoreCrossedRates {
            rates: Arc::new(WritesFail(store)),
            clock: fakes.clock.clone(),
        };

        let input = StoreCrossedRatesInput {
            updated_at: UPDATED,
            pairs: the_spikes_pairs(),
        };
        assert_unavailable(use_case.execute(input).await);
    }
}
