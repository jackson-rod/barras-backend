//! Fakes of the three ports Home reads: the store over what the module's other fakes hold, and the
//! market prices and the rates a test hands in; and of the closes a day's snapshots read.

use std::cmp::Reverse;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::{InstrumentId, UserId};
use rust_decimal::Decimal;
use time::{Date, OffsetDateTime};

use super::{
    FakeAccountStore, FakeInvestmentStore, FakeSnapshotStore, FakeTransactionStore,
    FakeTransferStore, InvestmentRow, Outage, lock,
};
use crate::domain::activity::{ACTIVITY_LIMIT, MovementActivity};
use crate::domain::dashboard::{DayAmount, DaySum, StoredCapital};
use crate::domain::dashboard_holding::PricedInvestment;
use crate::domain::errors::CapitalError;
use crate::domain::exchange_rate::{Attribution, ExchangeRate};
use crate::domain::movement::{Movement, MovementFigures};
use crate::domain::movement_key::MovementKey;
use crate::domain::movement_kind::MovementKind;
use crate::domain::periods::{Periods, end_of};
use crate::domain::quantity::UnitPrice;
use crate::domain::valuation::{DayClose, InstrumentClose, InstrumentPrice};
use crate::ports::{AccountStore, DashboardStore, DayCloses, ExchangeRates, MarketPrices};

/// What the other fakes hold, as Home reads it.
#[derive(Debug, Default)]
pub struct FakeDashboardStore {
    accounts: Arc<FakeAccountStore>,
    investments: Arc<FakeInvestmentStore>,
    snapshots: Arc<FakeSnapshotStore>,
    transactions: Arc<FakeTransactionStore>,
    transfers: Arc<FakeTransferStore>,
    pub outage: Outage,
}

impl FakeDashboardStore {
    pub fn over(
        accounts: Arc<FakeAccountStore>,
        investments: Arc<FakeInvestmentStore>,
        snapshots: Arc<FakeSnapshotStore>,
        transactions: Arc<FakeTransactionStore>,
        transfers: Arc<FakeTransferStore>,
    ) -> Self {
        Self {
            accounts,
            investments,
            snapshots,
            transactions,
            transfers,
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
                    amount: DayAmount::new(row.amount)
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
        let transactions = self.transactions.latest(user);
        let transfers = self.transfers.latest(user);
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
            movements: latest_movements(rows.iter().filter(|row| row.user == user)),
            transactions,
            transfers,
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

fn latest_movements<'a>(rows: impl Iterator<Item = &'a InvestmentRow>) -> Vec<MovementActivity> {
    let mut activity: Vec<MovementActivity> = rows
        .flat_map(|row| row.movements.iter().map(move |movement| (row, *movement)))
        .filter(|(_, movement)| movement.kind() != MovementKind::PriceUpdate)
        .map(|(row, movement)| MovementActivity {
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

/// What the fake was asked for: the instruments, and the baseline days.
type Asked = (Vec<InstrumentId>, Vec<Date>);

/// Whom every price of `FakeMarketPrices` is owed to.
pub const FAKE_MARKET_SOURCE: Attribution = Attribution {
    source: "The market",
    text: "Prices of the market",
    link: "https://market.example",
};

/// The prices in force a test hands in: whether a quote is in force is for the module that owns the
/// quotes to say, so one out of force is one never handed in.
#[derive(Debug, Default)]
pub struct FakeMarketPrices {
    quoted: Mutex<Vec<InstrumentPrice>>,
    asked: Mutex<Vec<Asked>>,
    pub outage: Outage,
}

impl FakeMarketPrices {
    /// Puts a price in force. It panics on a text that is no number.
    pub fn quote(&self, instrument: InstrumentId, price: &str, quote_at: OffsetDateTime) {
        lock(&self.quoted).push(InstrumentPrice {
            instrument,
            price: number(price),
            quote_at,
            closes: Vec::new(),
            attributions: vec![FAKE_MARKET_SOURCE],
        });
    }

    /// Closes the day at a price, for an instrument quoted already.
    pub fn close(&self, instrument: InstrumentId, day: Date, price: &str) {
        let mut quoted = lock(&self.quoted);
        let of_it = quoted.iter_mut().filter(|own| own.instrument == instrument);
        let price = number(price);
        of_it.for_each(|own| own.closes.push(DayClose { day, price }));
    }

    /// Each read that was made, in order.
    pub fn asked(&self) -> Vec<Asked> {
        lock(&self.asked).clone()
    }
}

#[allow(clippy::expect_used)] // test support: a price a test writes must be a number
fn number(text: &str) -> Decimal {
    text.parse().expect("a test's price is a number")
}

#[async_trait]
impl MarketPrices for FakeMarketPrices {
    async fn in_force(
        &self,
        instruments: &[InstrumentId],
        baselines: &[Date],
    ) -> Result<Vec<InstrumentPrice>, CapitalError> {
        lock(&self.asked).push((instruments.to_vec(), baselines.to_vec()));
        self.outage.check()?;
        let mut prices = lock(&self.quoted).clone();
        prices.retain(|price| instruments.contains(&price.instrument));
        for price in &mut prices {
            price.closes.retain(|close| baselines.contains(&close.day));
        }
        Ok(prices)
    }
}

/// The closes of each day a test hands in.
#[derive(Debug, Default)]
pub struct FakeDayCloses {
    closes: Mutex<Vec<(Date, InstrumentClose)>>,
    pub outage: Outage,
}

impl FakeDayCloses {
    /// Closes the day at a price. It panics on a text that is no unit price.
    #[allow(clippy::expect_used)] // test support: a price a test writes must be a unit price
    pub fn close(&self, instrument: InstrumentId, day: Date, price: &str) {
        let price = UnitPrice::new(number(price)).expect("a test's price is a unit price");
        lock(&self.closes).push((day, InstrumentClose { instrument, price }));
    }
}

#[async_trait]
impl DayCloses for FakeDayCloses {
    async fn closes_of(&self, day: Date) -> Result<Vec<InstrumentClose>, CapitalError> {
        self.outage.check()?;
        let closes = lock(&self.closes);
        let of_day = closes.iter().filter(|(closed, _)| *closed == day);
        Ok(of_day.map(|(_, close)| *close).collect())
    }
}
