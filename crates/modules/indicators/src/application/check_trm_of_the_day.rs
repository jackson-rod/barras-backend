//! `CheckTrmOfTheDay`: whether the dollar's rate of the run's day is stored, which `fx_pairs` asks
//! before its fetch, so that a day without its TRM costs the pairs' source no request.

use std::sync::Arc;

use barras_kernel::{Clock, Currency, bogota_date};

use crate::domain::errors::IndicatorsError;
use crate::ports::RateStore;

/// Answers whether the store holds the dollar's rate of the run's Bogotá day, as
/// `StoreCrossedRates` needs it: that exact day's, never an older one.
pub struct CheckTrmOfTheDay {
    pub rates: Arc<dyn RateStore>,
    pub clock: Arc<dyn Clock>,
}

impl CheckTrmOfTheDay {
    pub async fn execute(&self) -> Result<(), IndicatorsError> {
        let run_day = bogota_date(self.clock.now());
        match self.rates.rate_on(Currency::USD, run_day).await? {
            Some(_) => Ok(()),
            None => Err(IndicatorsError::TrmMissing),
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::OffsetDateTime;
    use time::macros::{date, datetime};

    use super::*;
    use crate::application::tests::{assert_unavailable, usd};
    use crate::domain::rate::tests::rate;
    use crate::domain::rate::{Rate, RateSource};
    use crate::testing::Fakes;

    // 06:30 in Bogotá, when `fx_pairs` runs.
    const RUN: OffsetDateTime = datetime!(2026-12-18 11:30 UTC);

    fn fakes_at(now: OffsetDateTime) -> Fakes {
        let fakes = Fakes::default();
        fakes.clock.set(now);
        fakes
    }

    #[tokio::test]
    async fn the_dollars_rate_of_the_runs_day_is_enough() {
        let fakes = fakes_at(RUN);
        fakes.store.hold(&[usd(date!(2026 - 12 - 18), "3459.43")]);

        assert!(fakes.check_trm_of_the_day().execute().await.is_ok());
    }

    #[tokio::test]
    async fn no_dollars_rate_of_its_day_is_trm_missing_though_others_exist() {
        let fakes = fakes_at(RUN);
        let euro = Rate {
            currency: Currency::EUR,
            valid_on: date!(2026 - 12 - 18),
            cop_per_unit: rate("3706.386535"),
            source: RateSource::OpenErApi,
        };
        fakes
            .store
            .hold(&[usd(date!(2026 - 12 - 17), "3461.02"), euro]);

        let error = fakes.check_trm_of_the_day().execute().await.unwrap_err();

        assert_eq!(error.code(), IndicatorsError::TRM_MISSING);
    }

    #[tokio::test]
    async fn the_runs_day_is_bogotas() {
        // 04:30 UTC is 23:30 of the day before in Bogotá.
        let fakes = fakes_at(datetime!(2026-12-18 04:30 UTC));
        fakes.store.hold(&[usd(date!(2026 - 12 - 18), "3459.43")]);
        let error = fakes.check_trm_of_the_day().execute().await.unwrap_err();
        assert_eq!(error.code(), IndicatorsError::TRM_MISSING);

        fakes.store.hold(&[usd(date!(2026 - 12 - 17), "3461.02")]);
        assert!(fakes.check_trm_of_the_day().execute().await.is_ok());
    }

    #[tokio::test]
    async fn the_read_failing_is_unavailable() {
        let fakes = fakes_at(RUN);
        fakes.store.outage.set(true);

        assert_unavailable(fakes.check_trm_of_the_day().execute().await);
    }
}
