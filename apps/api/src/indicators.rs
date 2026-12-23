//! Indicators' ports as `barras-api` wires them (BAR-39 plan, task 5): Postgres keeps the official
//! figures, the rates and what the banks pay, which `barras-ingest` writes, read on the read pool.
//! Whom each is owed to comes from the provider that brings it.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::IndicatorsUseCases;
use barras_adapter_postgres::{BankRateRepository, ObservationRepository, Pools, RateRepository};
use barras_adapter_providers::{
    Attribution as Credit, BANK_RATES_ATTRIBUTION, OECD_ATTRIBUTION, TRM_ATTRIBUTION,
};
use barras_indicators::application::{GetIndicators, ListBankRates, ListObservations};
use barras_indicators::domain::attribution::Attribution;
use barras_indicators::domain::bank_rate::BankRate;
use barras_indicators::domain::errors::IndicatorsError;
use barras_indicators::domain::in_force::RateInForce;
use barras_indicators::domain::observation::{LatestFigures, Observation};
use barras_indicators::domain::period::Period;
use barras_indicators::domain::rate::Rate;
use barras_indicators::domain::series::Series;
use barras_indicators::ports::{BankRateStore, ObservationStore, RateStore};
use barras_kernel::{Clock, Currency, SystemClock};
use time::{Date, OffsetDateTime};

/// Every port indicators' use cases take, and the clock they read.
pub struct IndicatorsPorts {
    observations: Arc<dyn ObservationStore>,
    rates: Arc<dyn RateStore>,
    bank_rates: Arc<dyn BankRateStore>,
    clock: Arc<dyn Clock>,
}

impl IndicatorsPorts {
    /// The three stores on `pools`, at the time `clock` gives: identity's own, in the binary.
    /// Nothing connects until one is used.
    pub fn wire(pools: &Pools, clock: Arc<dyn Clock>) -> Self {
        Self {
            observations: Arc::new(ObservationRepository::new(pools)),
            rates: Arc::new(RateRepository::new(pools)),
            bank_rates: Arc::new(BankRateRepository::new(pools)),
            clock,
        }
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        Self {
            observations: Arc::new(Unwired),
            rates: Arc::new(Unwired),
            bank_rates: Arc::new(Unwired),
            clock: Arc::new(SystemClock),
        }
    }

    /// The use cases of the routes of indicators, on these ports.
    pub(crate) fn use_cases(&self) -> IndicatorsUseCases {
        IndicatorsUseCases {
            get_indicators: GetIndicators {
                observations: Arc::clone(&self.observations),
                rates: Arc::clone(&self.rates),
                series_attribution: owed_to(OECD_ATTRIBUTION),
                trm_attribution: owed_to(TRM_ATTRIBUTION),
                clock: Arc::clone(&self.clock),
            },
            list_observations: ListObservations {
                observations: Arc::clone(&self.observations),
                attribution: owed_to(OECD_ATTRIBUTION),
                clock: Arc::clone(&self.clock),
            },
            list_bank_rates: ListBankRates {
                rates: Arc::clone(&self.bank_rates),
                attribution: owed_to(BANK_RATES_ATTRIBUTION),
                clock: Arc::clone(&self.clock),
            },
        }
    }
}

fn owed_to(credit: Credit) -> Attribution {
    Attribution {
        source: credit.source,
        text: credit.text,
        link: credit.link,
    }
}

/// The stores of the offline app: each call answers unavailable.
#[derive(Debug)]
struct Unwired;

impl Unwired {
    fn unavailable<T>() -> Result<T, IndicatorsError> {
        Err(IndicatorsError::Unavailable(Box::new(Self)))
    }
}

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("indicators is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

#[async_trait]
impl ObservationStore for Unwired {
    async fn holds(&self, _series: Series) -> Result<bool, IndicatorsError> {
        Self::unavailable()
    }

    async fn upsert(
        &self,
        _series: Series,
        _observations: &[Observation],
        _fetched_at: OffsetDateTime,
    ) -> Result<(), IndicatorsError> {
        Self::unavailable()
    }

    async fn latest(&self) -> Result<Vec<LatestFigures>, IndicatorsError> {
        Self::unavailable()
    }

    async fn newest(
        &self,
        _series: Series,
        _before: Option<Period>,
        _limit: u32,
    ) -> Result<Vec<Observation>, IndicatorsError> {
        Self::unavailable()
    }
}

#[async_trait]
impl RateStore for Unwired {
    async fn upsert(
        &self,
        _rates: &[Rate],
        _fetched_at: OffsetDateTime,
    ) -> Result<(), IndicatorsError> {
        Self::unavailable()
    }

    async fn rate_on(
        &self,
        _currency: Currency,
        _day: Date,
    ) -> Result<Option<Rate>, IndicatorsError> {
        Self::unavailable()
    }

    async fn in_force(
        &self,
        _days: &[Date],
        _currencies: &[Currency],
    ) -> Result<Vec<RateInForce>, IndicatorsError> {
        Self::unavailable()
    }
}

#[async_trait]
impl BankRateStore for Unwired {
    async fn upsert(&self, _rates: &[BankRate]) -> Result<(), IndicatorsError> {
        Self::unavailable()
    }

    async fn latest(&self, _oldest: Date) -> Result<Vec<BankRate>, IndicatorsError> {
        Self::unavailable()
    }

    async fn prune(&self, _before: Date) -> Result<u64, IndicatorsError> {
        Self::unavailable()
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError as _;

    use super::*;

    // The use cases on them are asked over HTTP, in `e2e_indicators`; only barras-ingest writes,
    // so each method is asked here straight.
    #[tokio::test]
    async fn every_call_of_the_offline_stores_answers_unavailable() {
        let ports = IndicatorsPorts::offline();
        let (now, today) = (OffsetDateTime::UNIX_EPOCH, Date::MIN);
        let dollar = Currency::new("USD").unwrap();
        let (months, rates, banks) = (ports.observations, ports.rates, ports.bank_rates);

        let answers = [
            months.holds(Series::Inflation).await.err(),
            months.upsert(Series::Inflation, &[], now).await.err(),
            months.latest().await.err(),
            months.newest(Series::Inflation, None, 1).await.err(),
            rates.upsert(&[], now).await.err(),
            rates.rate_on(dollar, today).await.err(),
            rates.in_force(&[today], &[dollar]).await.err(),
            banks.upsert(&[]).await.err(),
            banks.latest(today).await.err(),
            banks.prune(today).await.err(),
        ];

        for answer in answers {
            assert_eq!(answer.unwrap().code(), IndicatorsError::UNAVAILABLE);
        }
    }
}
