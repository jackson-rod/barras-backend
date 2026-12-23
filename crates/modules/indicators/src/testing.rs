//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. The stores keep to their ports' contracts as the Postgres adapter does: one row a key,
//! which a later write replaces, and the rate in force as `in_force::pick` gives it.
#![allow(clippy::expect_used)] // test support: a sample that cannot be built must fail the test

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::{Currency, FixedClock, Institution};
use rust_decimal::Decimal;
use thiserror::Error;
use time::{Date, OffsetDateTime};

use crate::application::{
    CheckTrmOfTheDay, GetIndicators, GetRatesInForce, ListBankRates, ListObservations,
    PruneBankRates, StoreBankRates, StoreCrossedRates, StoreObservations, StoreTrm,
};
use crate::domain::attribution::Attribution;
use crate::domain::bank_rate::{BankProduct, BankRate, CDT_TERMS, PublishedRate};
use crate::domain::errors::{Cause, IndicatorsError};
use crate::domain::in_force::{self, RateInForce};
use crate::domain::observation::{LatestFigures, Observation, PublishedMonth};
use crate::domain::percent::Percent;
use crate::domain::period::Period;
use crate::domain::rate::Rate;
use crate::domain::series::Series;
use crate::ports::{BankRateSource, BankRateStore, ObservationStore, RateStore, SeriesSource};

/// The attributions of the fakes' use cases.
pub const DANE: Attribution = sample("DANE");
pub const TRM: Attribution = sample("TRM");
pub const BANKS: Attribution = sample("Banks");

const fn sample(source: &'static str) -> Attribution {
    Attribution {
        source,
        text: "A sample",
        link: "https://example.com/",
    }
}

/// A month of a series; `period` as `2026-11`, `value` in range.
pub fn observation(period: &str, value: &str) -> Observation {
    Observation {
        period: Period::parse(period).expect("the test gives a month"),
        value: Percent::new(decimal(value)).expect("the test gives a percent"),
    }
}

/// A month as a source publishes it, whatever its period says.
pub fn published(period: &str, value: &str) -> PublishedMonth {
    PublishedMonth {
        period: period.to_owned(),
        value: Some(decimal(value)),
    }
}

/// The CDT whose shortest term is `min_days`.
pub fn cdt(min_days: u16) -> BankProduct {
    let term = CDT_TERMS.into_iter().find(|of| of.min_days() == min_days);
    BankProduct::Cdt(term.expect("the test names a term"))
}

fn decimal(text: &str) -> Decimal {
    Decimal::from_str_exact(text).expect("the test gives a decimal")
}

// A test that panics while it holds a lock leaves the data as it was, which is all a fake needs.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a fake's outage gives as the source of its error.
#[derive(Debug, Error)]
#[error("the fake is down")]
struct Down;

/// A switch that makes a fake fail every call as what it stands for would while it is down.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    pub fn set(&self, down: bool) {
        self.0.store(down, Ordering::SeqCst);
    }

    /// A store's check.
    fn check(&self) -> Result<(), IndicatorsError> {
        self.check_as(IndicatorsError::Unavailable)
    }

    fn check_as(&self, failure: fn(Cause) -> IndicatorsError) -> Result<(), IndicatorsError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(failure(Box::new(Down)));
        }
        Ok(())
    }
}

/// One call of `upsert`: the rates it was handed, in order, and the time they were fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upsert {
    pub rates: Vec<Rate>,
    pub fetched_at: OffsetDateTime,
}

/// The rates, one row per currency and day, as the table `fx_rates` keeps them, and a record of
/// each `upsert`.
#[derive(Debug, Default)]
pub struct FakeRateStore {
    rows: Mutex<Vec<Rate>>,
    upserts: Mutex<Vec<Upsert>>,
    pub outage: Outage,
}

impl FakeRateStore {
    /// Writes the rows as an earlier run would have, without recording an upsert: a row of the
    /// same currency and day is replaced.
    pub fn hold(&self, rates: &[Rate]) {
        let mut rows = lock(&self.rows);
        for rate in rates {
            rows.retain(|row| (row.currency, row.valid_on) != (rate.currency, rate.valid_on));
            rows.push(*rate);
        }
    }

    /// Each call of `upsert` that succeeded, in order.
    pub fn upserts(&self) -> Vec<Upsert> {
        lock(&self.upserts).clone()
    }
}

#[async_trait]
impl RateStore for FakeRateStore {
    async fn upsert(
        &self,
        rates: &[Rate],
        fetched_at: OffsetDateTime,
    ) -> Result<(), IndicatorsError> {
        self.outage.check()?;
        self.hold(rates);
        lock(&self.upserts).push(Upsert {
            rates: rates.to_vec(),
            fetched_at,
        });
        Ok(())
    }

    async fn rate_on(
        &self,
        currency: Currency,
        day: Date,
    ) -> Result<Option<Rate>, IndicatorsError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        Ok(rows
            .iter()
            .find(|row| (row.currency, row.valid_on) == (currency, day))
            .copied())
    }

    async fn in_force(
        &self,
        days: &[Date],
        currencies: &[Currency],
    ) -> Result<Vec<RateInForce>, IndicatorsError> {
        self.outage.check()?;
        Ok(in_force::pick(&lock(&self.rows), days, currencies))
    }
}

/// The months of each series, each with the time it was fetched at.
#[derive(Debug, Default)]
pub struct FakeObservations {
    rows: Mutex<HashMap<(Series, Period), (Observation, OffsetDateTime)>>,
    pub outage: Outage,
}

impl FakeObservations {
    /// Writes the months as an earlier run would have, fetched at the Unix epoch.
    pub fn hold(&self, series: Series, observations: &[Observation]) {
        self.write(series, observations, OffsetDateTime::UNIX_EPOCH);
    }

    fn write(&self, series: Series, observations: &[Observation], fetched_at: OffsetDateTime) {
        let rows = observations
            .iter()
            .map(|&one| ((series, one.period), (one, fetched_at)));
        lock(&self.rows).extend(rows);
    }

    /// The months of the series and when each was fetched, the newest first.
    pub fn kept(&self, series: Series) -> Vec<(Observation, OffsetDateTime)> {
        let rows = lock(&self.rows);
        let mut kept: Vec<_> = rows
            .iter()
            .filter(|((of, _), _)| *of == series)
            .map(|(_, &row)| row)
            .collect();
        kept.sort_by_key(|(one, _)| std::cmp::Reverse(one.period));
        kept
    }
}

#[async_trait]
impl ObservationStore for FakeObservations {
    async fn upsert(
        &self,
        series: Series,
        observations: &[Observation],
        fetched_at: OffsetDateTime,
    ) -> Result<(), IndicatorsError> {
        self.outage.check()?;
        self.write(series, observations, fetched_at);
        Ok(())
    }

    async fn latest(&self) -> Result<Vec<LatestFigures>, IndicatorsError> {
        self.outage.check()?;
        let of = |series| {
            let kept = self.kept(series);
            let &(latest, _) = kept.first()?;
            let before = latest.period.back(1);
            let previous = kept.iter().find(|(one, _)| one.period == before);
            Some(LatestFigures {
                series,
                latest,
                previous: previous.map(|&(one, _)| one),
            })
        };
        Ok([Series::Unemployment, Series::Inflation]
            .into_iter()
            .filter_map(of)
            .collect())
    }

    async fn newest(
        &self,
        series: Series,
        before: Option<Period>,
        limit: u32,
    ) -> Result<Vec<Observation>, IndicatorsError> {
        self.outage.check()?;
        Ok(self
            .kept(series)
            .into_iter()
            .map(|(one, _)| one)
            .filter(|one| before.is_none_or(|before| one.period < before))
            .take(limit as usize)
            .collect())
    }
}

/// A source that answers each series the months a test gave it, all of them whatever is asked, and
/// records each call; without months given, it answers none.
#[derive(Debug, Default)]
pub struct FakeSeriesSource {
    months: Mutex<HashMap<Series, Vec<PublishedMonth>>>,
    failing: Mutex<Vec<Series>>,
    asked: Mutex<Vec<(Series, Period)>>,
}

impl FakeSeriesSource {
    pub fn answer(&self, series: Series, months: impl IntoIterator<Item = PublishedMonth>) {
        lock(&self.months).insert(series, months.into_iter().collect());
    }

    /// Makes every read of the series fail from now on.
    pub fn fail(&self, series: Series) {
        lock(&self.failing).push(series);
    }

    /// Each call, the failed ones too, in order.
    pub fn asked(&self) -> Vec<(Series, Period)> {
        lock(&self.asked).clone()
    }
}

#[async_trait]
impl SeriesSource for FakeSeriesSource {
    async fn months(
        &self,
        series: Series,
        from: Period,
    ) -> Result<Vec<PublishedMonth>, IndicatorsError> {
        lock(&self.asked).push((series, from));
        if lock(&self.failing).contains(&series) {
            return Err(IndicatorsError::SeriesFailed(Box::new(Down)));
        }
        let months = lock(&self.months);
        Ok(months.get(&series).cloned().unwrap_or_default())
    }
}

/// The rates of the banks.
#[derive(Debug, Default)]
pub struct FakeBankRates {
    rows: Mutex<Vec<BankRate>>,
    pub outage: Outage,
}

impl FakeBankRates {
    /// Writes the rates as an earlier run would have.
    pub fn hold(&self, rates: &[BankRate]) {
        let key = |rate: &BankRate| (rate.institution, rate.product, rate.cut_date);
        let mut rows = lock(&self.rows);
        for rate in rates {
            rows.retain(|row| key(row) != key(rate));
            rows.push(*rate);
        }
    }

    /// Every rate kept, in the order last written.
    pub fn kept(&self) -> Vec<BankRate> {
        lock(&self.rows).clone()
    }
}

#[async_trait]
impl BankRateStore for FakeBankRates {
    async fn upsert(&self, rates: &[BankRate]) -> Result<(), IndicatorsError> {
        self.outage.check()?;
        self.hold(rates);
        Ok(())
    }

    async fn latest(&self, oldest: Date) -> Result<Vec<BankRate>, IndicatorsError> {
        self.outage.check()?;
        let mut rows = self.kept();
        rows.retain(|row| row.cut_date >= oldest);
        let newer = |row: &BankRate, other: &BankRate| {
            (other.institution, other.product.code()) == (row.institution, row.product.code())
                && other.cut_date > row.cut_date
        };
        let every = rows.clone();
        rows.retain(|row| !every.iter().any(|other| newer(row, other)));
        Ok(rows)
    }

    async fn prune(&self, before: Date) -> Result<u64, IndicatorsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let held = rows.len();
        rows.retain(|row| row.cut_date >= before);
        Ok((held - rows.len()) as u64)
    }
}

/// A source that answers the rates a test gave it, all of them whatever is asked, and records each
/// call. It reads no bank in particular until a test names some.
#[derive(Debug, Default)]
pub struct FakeBankRateSource {
    institutions: Mutex<Vec<Institution>>,
    rates: Mutex<Vec<PublishedRate>>,
    asked: Mutex<Vec<Date>>,
    pub outage: Outage,
}

impl FakeBankRateSource {
    /// Names the banks it reads.
    pub fn reads(&self, institutions: impl IntoIterator<Item = Institution>) {
        *lock(&self.institutions) = institutions.into_iter().collect();
    }

    pub fn answer(&self, rates: Vec<PublishedRate>) {
        *lock(&self.rates) = rates;
    }

    /// The first day of each call that succeeded, in order.
    pub fn asked(&self) -> Vec<Date> {
        lock(&self.asked).clone()
    }
}

#[async_trait]
impl BankRateSource for FakeBankRateSource {
    fn institutions(&self) -> Vec<Institution> {
        lock(&self.institutions).clone()
    }

    async fn rates(&self, from: Date) -> Result<Vec<PublishedRate>, IndicatorsError> {
        self.outage.check_as(IndicatorsError::BankRatesFailed)?;
        lock(&self.asked).push(from);
        Ok(lock(&self.rates).clone())
    }
}

/// The fakes and a clock at the Unix epoch, and the module's use cases built on them.
pub struct Fakes {
    pub clock: Arc<FixedClock>,
    pub store: Arc<FakeRateStore>,
    pub observations: Arc<FakeObservations>,
    pub series: Arc<FakeSeriesSource>,
    pub bank_rates: Arc<FakeBankRates>,
    pub bank_source: Arc<FakeBankRateSource>,
}

impl Default for Fakes {
    fn default() -> Self {
        Self {
            clock: Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH)),
            store: Arc::default(),
            observations: Arc::default(),
            series: Arc::default(),
            bank_rates: Arc::default(),
            bank_source: Arc::default(),
        }
    }
}

impl Fakes {
    pub fn store_trm(&self) -> StoreTrm {
        StoreTrm {
            rates: self.store.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn store_crossed_rates(&self) -> StoreCrossedRates {
        StoreCrossedRates {
            rates: self.store.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn check_trm_of_the_day(&self) -> CheckTrmOfTheDay {
        CheckTrmOfTheDay {
            rates: self.store.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_rates_in_force(&self) -> GetRatesInForce {
        GetRatesInForce {
            rates: self.store.clone(),
        }
    }

    pub fn store_observations(&self) -> StoreObservations {
        StoreObservations {
            source: self.series.clone(),
            observations: self.observations.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_indicators(&self) -> GetIndicators {
        GetIndicators {
            observations: self.observations.clone(),
            rates: self.store.clone(),
            series_attribution: DANE,
            trm_attribution: TRM,
            clock: self.clock.clone(),
        }
    }

    pub fn list_observations(&self) -> ListObservations {
        ListObservations {
            observations: self.observations.clone(),
            attribution: DANE,
            clock: self.clock.clone(),
        }
    }

    pub fn store_bank_rates(&self) -> StoreBankRates {
        StoreBankRates {
            source: self.bank_source.clone(),
            rates: self.bank_rates.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn list_bank_rates(&self) -> ListBankRates {
        ListBankRates {
            rates: self.bank_rates.clone(),
            attribution: BANKS,
            clock: self.clock.clone(),
        }
    }

    pub fn prune_bank_rates(&self) -> PruneBankRates {
        PruneBankRates {
            rates: self.bank_rates.clone(),
            clock: self.clock.clone(),
        }
    }
}
