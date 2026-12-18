//! `RateStore`, where the rates live (BAR-21 plan S4).

use async_trait::async_trait;
use barras_kernel::Currency;
use time::{Date, OffsetDateTime};

use crate::domain::errors::IndicatorsError;
use crate::domain::in_force::RateInForce;
use crate::domain::rate::Rate;

/// The rates of each currency, one row per currency and day, as `barras.fx_rates` keeps them.
/// Every failure of the store is `Unavailable`, with what lay behind it as its source.
#[async_trait]
pub trait RateStore: Send + Sync {
    /// Writes the rates in one statement, keyed by currency and day: a row held already takes
    /// the new value, source and `fetched_at`, so a run done twice is harmless. `fetched_at` is
    /// the time the use case read from the kernel's `Clock`.
    async fn upsert(
        &self,
        rates: &[Rate],
        fetched_at: OffsetDateTime,
    ) -> Result<(), IndicatorsError>;

    /// The currency's row of that exact day, or `None`: no earlier row takes its place.
    async fn rate_on(&self, currency: Currency, day: Date)
    -> Result<Option<Rate>, IndicatorsError>;

    /// The rate in force of each currency on each day, in one statement, as `in_force::pick`
    /// answers it: a currency with no row at or before a day is absent for that day.
    async fn in_force(
        &self,
        days: &[Date],
        currencies: &[Currency],
    ) -> Result<Vec<RateInForce>, IndicatorsError>;
}
