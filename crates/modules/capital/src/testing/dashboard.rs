//! Fakes of the two ports Home reads: the store over what the module's other fakes hold, and the
//! rates a test hands in.

use std::cmp::Reverse;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::UserId;
use time::{Date, OffsetDateTime};

use super::{
    FakeAccountStore, FakeInvestmentStore, FakeSnapshotStore, InvestmentRow, Outage, lock,
};
use crate::domain::activity::{ACTIVITY_LIMIT, Activity};
use crate::domain::amount::Value;
use crate::domain::dashboard::{DaySum, StoredCapital};
use crate::domain::dashboard_holding::PricedInvestment;
use crate::domain::errors::CapitalError;
use crate::domain::exchange_rate::ExchangeRate;
use crate::domain::movement::{Movement, MovementFigures};
use crate::domain::movement_key::MovementKey;
use crate::domain::movement_kind::MovementKind;
use crate::domain::periods::{Periods, end_of};
use crate::domain::quantity::UnitPrice;
use crate::ports::{AccountStore, DashboardStore, ExchangeRates};

/// What the other fakes hold, as Home reads it.
#[derive(Debug, Default)]
pub struct FakeDashboardStore {
    accounts: Arc<FakeAccountStore>,
    investments: Arc<FakeInvestmentStore>,
    snapshots: Arc<FakeSnapshotStore>,
    pub outage: Outage,
}

impl FakeDashboardStore {
    pub fn over(
        accounts: Arc<FakeAccountStore>,
        investments: Arc<FakeInvestmentStore>,
        snapshots: Arc<FakeSnapshotStore>,
    ) -> Self {
        Self {
            accounts,
            investments,
            snapshots,
            outage: Outage::default(),
        }
    }

    fn snapshots_of(&self, user: UserId, days: &[Date]) -> Result<Vec<DaySum>, CapitalError> {
        let rows = self.snapshots.rows().into_iter();
        rows.filter(|row| row.user == user && days.contains(&row.day))
            .map(|row| {
                Ok(DaySum {
                    day: row.day,
                    class: row.class,
                    currency: row.currency,
                    amount: Value::new(row.amount)
                        .map_err(|error| CapitalError::Unavailable(Box::new(error)))?,
                })
            })
            .collect()
    }
}

#[async_trait]
impl DashboardStore for FakeDashboardStore {
    async fn read(
        &self,
        user: UserId,
        baselines: Periods<Date>,
    ) -> Result<StoredCapital, CapitalError> {
        self.outage.check()?;
        let accounts = self.accounts.list(user).await?;
        let Periods {
            one_day,
            seven_days,
            thirty_days,
        } = baselines;
        let snapshots = self.snapshots_of(user, &[one_day, seven_days, thirty_days])?;
        let rows = lock(&self.investments.rows);
        let investments = rows.iter().filter(|row| row.is_active_of(user));
        let investments = investments.map(|row| PricedInvestment {
            investment: row.investment.clone(),
            past_prices: baselines.map(|day| price_before(&row.movements, end_of(day))),
        });
        Ok(StoredCapital {
            accounts,
            investments: investments.collect(),
            snapshots,
            activity: latest_activity(rows.iter().filter(|row| row.user == user)),
        })
    }
}

/// The unit price of the latest movement with one that is dated before `end`.
fn price_before(movements: &[Movement], end: OffsetDateTime) -> Option<UnitPrice> {
    let dated = movements
        .iter()
        .filter(|movement| movement.occurred_at() < end);
    let priced = dated.filter_map(|movement| match movement.figures() {
        MovementFigures::Trade { unit_price, .. } | MovementFigures::Price { unit_price } => {
            Some((MovementKey::of(movement), unit_price))
        }
        MovementFigures::Cash { .. } => None,
    });
    priced.max_by_key(|(key, _)| *key).map(|(_, price)| price)
}

fn latest_activity<'a>(rows: impl Iterator<Item = &'a InvestmentRow>) -> Vec<Activity> {
    let mut activity: Vec<Activity> = rows
        .flat_map(|row| row.movements.iter().map(move |movement| (row, *movement)))
        .filter(|(_, movement)| movement.kind() != MovementKind::PriceUpdate)
        .map(|(row, movement)| Activity {
            movement,
            investment: row.investment.id,
            name: row.investment.name.clone(),
            class: row.investment.class,
            currency: row.investment.currency,
        })
        .collect();
    activity.sort_by_key(|activity| Reverse(MovementKey::of(&activity.movement)));
    activity.truncate(ACTIVITY_LIMIT);
    activity
}

/// The rates a test hands in, each in force from its day until the next of its currency.
#[derive(Debug, Default)]
pub struct FakeExchangeRates {
    rates: Mutex<Vec<ExchangeRate>>,
    pub outage: Outage,
}

impl FakeExchangeRates {
    pub fn put(&self, rate: ExchangeRate) {
        lock(&self.rates).push(rate);
    }
}

#[async_trait]
impl ExchangeRates for FakeExchangeRates {
    async fn in_force(&self, days: &[Date]) -> Result<Vec<ExchangeRate>, CapitalError> {
        self.outage.check()?;
        let rates = lock(&self.rates);
        let on = |day: Date| {
            let dated: Vec<&ExchangeRate> = rates.iter().filter(|rate| rate.day <= day).collect();
            let latest = |rate: &&ExchangeRate| {
                !dated
                    .iter()
                    .any(|other| other.currency == rate.currency && other.day > rate.day)
            };
            let in_force = dated.iter().copied().filter(latest).cloned();
            in_force
                .map(|rate| ExchangeRate { day, ..rate })
                .collect::<Vec<_>>()
        };
        Ok(days.iter().copied().flat_map(on).collect())
    }
}
