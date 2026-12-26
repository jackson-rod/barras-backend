//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. Each keeps to its port's contract as the Postgres adapter and the bridges do.

mod goal_store;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::{Currency, Figure, FixedClock, TimeZone, UserId, round_money};
use rust_decimal::Decimal;
use thiserror::Error;
use time::macros::datetime;

use crate::application::{
    AchieveGoal, CloseGoal, CreateGoal, DeleteContribution, EditGoal, GetGoal, ListContributions,
    ListGoals, MoveMoney, RecordContribution,
};
use crate::domain::errors::GoalsError;
use crate::domain::place::{Place, PlaceId};
use crate::domain::summary::{Attribution, Converted, CurrencySum};
use crate::ports::{Conversion, Person, PersonSettings, Places};

pub use goal_store::{FakeGoalStore, TOKYO};

// A test that panics while it holds a lock leaves the data as it was, which is all a fake needs.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a fake's outage gives as the source of its error.
#[derive(Debug, Error)]
#[error("the fake is down")]
struct Down;

/// A switch that makes a fake fail as its system would while it is down: with `Unavailable`. It holds
/// how many calls still answer.
#[derive(Debug)]
pub struct Outage(AtomicUsize);

impl Default for Outage {
    fn default() -> Self {
        Self(AtomicUsize::new(Self::NEVER))
    }
}

impl Outage {
    const NEVER: usize = usize::MAX;

    pub fn set(&self, down: bool) {
        self.after(if down { 0 } else { Self::NEVER });
    }

    /// Goes down once `calls` more have answered.
    pub fn after(&self, calls: usize) {
        self.0.store(calls, Ordering::SeqCst);
    }

    fn check(&self) -> Result<(), GoalsError> {
        let left = self.0.load(Ordering::SeqCst);
        if left == 0 {
            return Err(GoalsError::Unavailable(Box::new(Down)));
        }
        if left != Self::NEVER {
            self.after(left - 1);
        }
        Ok(())
    }
}

/// Every person's accounts and investments.
#[derive(Debug, Default)]
pub struct FakePlaces {
    rows: Mutex<Vec<(UserId, Place)>>,
    pub outage: Outage,
    /// Of the market prices alone, which a place's currency does without.
    pub prices_outage: Outage,
}

impl FakePlaces {
    pub fn add(&self, user: UserId, place: Place) {
        lock(&self.rows).push((user, place));
    }

    /// Changes the place `id`, whoever's it is, as capital does when it is archived or spent from.
    pub fn change(&self, id: PlaceId, change: impl FnOnce(&mut Place)) {
        let mut rows = lock(&self.rows);
        if let Some((_, place)) = rows.iter_mut().find(|(_, place)| place.id == id) {
            change(place);
        }
    }

    fn named(&self, user: UserId, ids: &[PlaceId]) -> Vec<Place> {
        let rows = lock(&self.rows);
        let own = rows.iter().filter(|(owner, _)| *owner == user);
        let named = own.filter(|(_, place)| ids.contains(&place.id));
        named.map(|(_, place)| place.clone()).collect()
    }
}

#[async_trait]
impl Places for FakePlaces {
    async fn of(&self, user: UserId, ids: &[PlaceId]) -> Result<Vec<Place>, GoalsError> {
        self.outage.check()?;
        self.prices_outage.check()?;
        Ok(self.named(user, ids))
    }

    async fn currencies(
        &self,
        user: UserId,
        ids: &[PlaceId],
    ) -> Result<BTreeMap<PlaceId, Currency>, GoalsError> {
        self.outage.check()?;
        let named = self.named(user, ids).into_iter();
        Ok(named.map(|place| (place.id, place.currency)).collect())
    }
}

/// Whom every rate of `FakeConversion` is owed to.
pub const FAKE_RATE_SOURCE: Attribution = Attribution {
    source: "The bank",
    text: "Rates of the bank",
    link: "https://bank.example",
};

/// The pesos a unit is worth: 1 for the peso, 4,000 for the dollar, 5,000 for the euro, and no rate
/// for any other.
fn pesos_per(currency: Currency) -> Option<Decimal> {
    let rates = [
        (Currency::COP, Decimal::ONE),
        (Currency::USD, Decimal::from(4_000)),
        (Currency::EUR, Decimal::from(5_000)),
    ];
    let mut rates = rates.into_iter();
    rates
        .find(|(rated, _)| *rated == currency)
        .map(|(_, pesos)| pesos)
}

/// The conversion at rates that never change, for sums far from what a figure holds.
#[derive(Debug, Default)]
pub struct FakeConversion {
    pub outage: Outage,
}

#[async_trait]
impl Conversion for FakeConversion {
    async fn convert(&self, sums: &[CurrencySum], into: Currency) -> Result<Converted, GoalsError> {
        self.outage.check()?;
        let amounts = pesos_per(into).map(|per_unit| {
            let converted = |sum: &CurrencySum| {
                let pesos = sum.amount.amount() * pesos_per(sum.currency)?;
                Some(Figure::of_amount(round_money(pesos / per_unit)))
            };
            sums.iter().map(converted).collect()
        });
        Ok(Converted {
            amounts,
            sources: vec![FAKE_RATE_SOURCE],
        })
    }
}

/// What each person's settings say: the default zone and pesos, until a test says otherwise.
#[derive(Debug, Default)]
pub struct FakePerson {
    settings: Mutex<BTreeMap<UserId, PersonSettings>>,
    pub outage: Outage,
}

fn default_settings() -> PersonSettings {
    PersonSettings {
        zone: TimeZone::DEFAULT,
        display_currency: Currency::COP,
    }
}

impl FakePerson {
    pub fn change(&self, user: UserId, change: impl FnOnce(&mut PersonSettings)) {
        let mut settings = lock(&self.settings);
        change(settings.entry(user).or_insert_with(default_settings));
    }
}

#[async_trait]
impl Person for FakePerson {
    async fn of(&self, user: UserId) -> Result<PersonSettings, GoalsError> {
        self.outage.check()?;
        let settings = lock(&self.settings).get(&user).cloned();
        Ok(settings.unwrap_or_else(default_settings))
    }
}

/// Every fake of the module, and its use cases on them. The clock says noon of 25 December 2026 in
/// Bogotá.
pub struct Fakes {
    pub goals: Arc<FakeGoalStore>,
    pub places: Arc<FakePlaces>,
    pub conversion: Arc<FakeConversion>,
    pub person: Arc<FakePerson>,
    pub clock: Arc<FixedClock>,
}

impl Default for Fakes {
    fn default() -> Self {
        Self {
            goals: Arc::default(),
            places: Arc::default(),
            conversion: Arc::default(),
            person: Arc::default(),
            clock: Arc::new(FixedClock::new(datetime!(2026-12-25 17:00 UTC))),
        }
    }
}

impl Fakes {
    pub fn create_goal(&self) -> CreateGoal {
        CreateGoal {
            goals: self.goals.clone(),
            places: self.places.clone(),
            person: self.person.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_goal(&self) -> GetGoal {
        GetGoal {
            goals: self.goals.clone(),
            places: self.places.clone(),
            person: self.person.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn edit_goal(&self) -> EditGoal {
        EditGoal {
            goals: self.goals.clone(),
            places: self.places.clone(),
            person: self.person.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn achieve_goal(&self) -> AchieveGoal {
        AchieveGoal {
            goals: self.goals.clone(),
            places: self.places.clone(),
            person: self.person.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn record_contribution(&self) -> RecordContribution {
        RecordContribution {
            goals: self.goals.clone(),
            places: self.places.clone(),
            person: self.person.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn move_money(&self) -> MoveMoney {
        MoveMoney {
            goals: self.goals.clone(),
            places: self.places.clone(),
            person: self.person.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn delete_contribution(&self) -> DeleteContribution {
        DeleteContribution {
            goals: self.goals.clone(),
            places: self.places.clone(),
            person: self.person.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn close_goal(&self) -> CloseGoal {
        CloseGoal {
            goals: self.goals.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn list_contributions(&self) -> ListContributions {
        ListContributions {
            goals: self.goals.clone(),
            places: self.places.clone(),
        }
    }

    pub fn list_goals(&self) -> ListGoals {
        ListGoals {
            goals: self.goals.clone(),
            places: self.places.clone(),
            conversion: self.conversion.clone(),
            person: self.person.clone(),
            clock: self.clock.clone(),
        }
    }
}
