//! A fake of the module's port, in memory, for its own tests and for the tests of the crates that
//! wire it. It keeps to the port's contract as the Postgres adapter will: one row per currency and
//! day, which a later write replaces, and the rate in force as `in_force::pick` gives it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::{Currency, FixedClock};
use thiserror::Error;
use time::{Date, OffsetDateTime};

use crate::application::{CheckTrmOfTheDay, GetRatesInForce, StoreCrossedRates, StoreTrm};
use crate::domain::errors::IndicatorsError;
use crate::domain::in_force::{self, RateInForce};
use crate::domain::rate::Rate;
use crate::ports::RateStore;

// A test that panics while it holds a lock leaves the data as it was, which is all a fake needs.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a fake's outage gives as the source of its error.
#[derive(Debug, Error)]
#[error("the fake is down")]
struct Down;

/// A switch that makes the fake fail every call as Postgres would while it is down: with
/// `Unavailable`.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    pub fn set(&self, down: bool) {
        self.0.store(down, Ordering::SeqCst);
    }

    fn check(&self) -> Result<(), IndicatorsError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(IndicatorsError::Unavailable(Box::new(Down)));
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

/// The fake store and a clock at the Unix epoch, and the module's use cases built on them.
pub struct Fakes {
    pub clock: Arc<FixedClock>,
    pub store: Arc<FakeRateStore>,
}

impl Default for Fakes {
    fn default() -> Self {
        Self {
            clock: Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH)),
            store: Arc::default(),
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
}
