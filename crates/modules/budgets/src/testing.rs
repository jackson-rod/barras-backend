//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. Each keeps to its port's contract as the Postgres adapter and the bridges do.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::currencies::CURRENCIES;
use barras_kernel::{Figure, FixedClock, UserId};
use thiserror::Error;
use time::OffsetDateTime;
use time::macros::{date, datetime};

use crate::application::{CreateBudget, DeleteBudget, GetStart, ListBudgets, UpdateBudget};
use crate::domain::budget::{Budget, BudgetChange, BudgetId, CategoryId, NewBudget};
use crate::domain::errors::BudgetsError;
use crate::domain::spending::{Attribution, CurrencySpent, CurrentSpending, PeriodSpent};
use crate::domain::start::Declared;
use crate::ports::{BudgetStore, DeclaredProfile, ExpenseCategories, Spending};

// A test that panics while it holds a lock leaves the data as it was, which is all a fake needs.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a fake's outage gives as the source of its error.
#[derive(Debug, Error)]
#[error("the fake is down")]
struct Down;

/// A switch that makes a fake fail as its system would while it is down: with `Unavailable`.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    pub fn set(&self, down: bool) {
        self.0.store(down, Ordering::SeqCst);
    }

    fn check(&self) -> Result<(), BudgetsError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(BudgetsError::Unavailable(Box::new(Down)));
        }
        Ok(())
    }
}

/// Every person's budgets.
#[derive(Debug, Default)]
pub struct FakeBudgetStore {
    rows: Mutex<Vec<(UserId, Budget)>>,
    pub outage: Outage,
}

#[async_trait]
impl BudgetStore for FakeBudgetStore {
    async fn list(&self, user: UserId) -> Result<Vec<Budget>, BudgetsError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        let own = rows.iter().filter(|(owner, _)| *owner == user);
        let mut budgets: Vec<Budget> = own.map(|(_, budget)| budget.clone()).collect();
        budgets.sort_by_key(|budget| (budget.created_at, budget.id));
        Ok(budgets)
    }

    async fn create(
        &self,
        user: UserId,
        new: NewBudget,
        at: OffsetDateTime,
    ) -> Result<Budget, BudgetsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let taken = rows.iter().any(|(owner, kept)| {
            *owner == user && (kept.category, kept.period) == (new.category, new.period)
        });
        if taken {
            return Err(BudgetsError::BudgetExists);
        }
        let budget = new.open(at);
        rows.push((user, budget.clone()));
        Ok(budget)
    }

    async fn update(
        &self,
        user: UserId,
        id: BudgetId,
        change: BudgetChange,
        at: OffsetDateTime,
    ) -> Result<Budget, BudgetsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let mut own = rows.iter_mut().filter(|(owner, _)| *owner == user);
        let found = own.find(|(_, budget)| budget.id == id);
        let (_, budget) = found.ok_or(BudgetsError::BudgetNotFound)?;
        budget.limit = change.limit;
        budget.currency = change.currency;
        budget.updated_at = at;
        Ok(budget.clone())
    }

    async fn delete(&self, user: UserId, id: BudgetId) -> Result<(), BudgetsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let before = rows.len();
        rows.retain(|(owner, budget)| (*owner, budget.id) != (user, id));
        if rows.len() == before {
            return Err(BudgetsError::BudgetNotFound);
        }
        Ok(())
    }
}

/// The active categories of expenses each person made.
#[derive(Debug, Default)]
pub struct FakeExpenseCategories {
    active: Mutex<BTreeSet<(UserId, CategoryId)>>,
    pub outage: Outage,
}

impl FakeExpenseCategories {
    pub fn add(&self, user: UserId, id: CategoryId) {
        lock(&self.active).insert((user, id));
    }
}

#[async_trait]
impl ExpenseCategories for FakeExpenseCategories {
    async fn takes_budget(&self, user: UserId, id: CategoryId) -> Result<bool, BudgetsError> {
        self.outage.check()?;
        Ok(lock(&self.active).contains(&(user, id)))
    }
}

/// Whom every rate behind `FakeSpending` is owed to.
pub const FAKE_RATE_SOURCE: Attribution = Attribution {
    source: "The bank",
    text: "Rates of the bank",
    link: "https://bank.example",
};

/// What each person spent: nothing, in every currency, until a test says otherwise. The month is
/// December 2026, and the week the one of its 24th.
#[derive(Debug, Default)]
pub struct FakeSpending {
    spent: Mutex<BTreeMap<UserId, CurrentSpending>>,
    pub outage: Outage,
}

impl FakeSpending {
    pub fn change(&self, user: UserId, change: impl FnOnce(&mut CurrentSpending)) {
        change(lock(&self.spent).entry(user).or_insert_with(nothing));
    }

    pub fn of(&self, user: UserId) -> CurrentSpending {
        lock(&self.spent)
            .get(&user)
            .cloned()
            .unwrap_or_else(nothing)
    }
}

fn nothing() -> CurrentSpending {
    let converted = CURRENCIES.into_iter().map(|currency| CurrencySpent {
        currency,
        total: Figure::ZERO,
        by_category: vec![],
    });
    let converted: Vec<CurrencySpent> = converted.collect();
    let period = |first, last| PeriodSpent {
        first,
        last,
        converted: converted.clone(),
        unconverted: vec![],
    };
    CurrentSpending {
        month: period(date!(2026 - 12 - 01), date!(2026 - 12 - 31)),
        week: period(date!(2026 - 12 - 21), date!(2026 - 12 - 27)),
        sources: vec![FAKE_RATE_SOURCE],
    }
}

#[async_trait]
impl Spending for FakeSpending {
    async fn current(&self, user: UserId) -> Result<CurrentSpending, BudgetsError> {
        self.outage.check()?;
        Ok(self.of(user))
    }
}

/// What each person said at the onboarding: nothing, until a test says otherwise.
#[derive(Debug, Default)]
pub struct FakeDeclaredProfile {
    declared: Mutex<BTreeMap<UserId, Declared>>,
    pub outage: Outage,
}

impl FakeDeclaredProfile {
    pub fn set(&self, user: UserId, declared: Declared) {
        lock(&self.declared).insert(user, declared);
    }
}

#[async_trait]
impl DeclaredProfile for FakeDeclaredProfile {
    async fn of(&self, user: UserId) -> Result<Declared, BudgetsError> {
        self.outage.check()?;
        let declared = lock(&self.declared).get(&user).cloned();
        Ok(declared.unwrap_or(Declared {
            income: None,
            spending_percent: None,
            fixed_expenses: None,
        }))
    }
}

/// Every fake of the module, and its use cases on them.
pub struct Fakes {
    pub budgets: Arc<FakeBudgetStore>,
    pub categories: Arc<FakeExpenseCategories>,
    pub spending: Arc<FakeSpending>,
    pub profile: Arc<FakeDeclaredProfile>,
    pub clock: Arc<FixedClock>,
}

impl Default for Fakes {
    fn default() -> Self {
        Self {
            budgets: Arc::default(),
            categories: Arc::default(),
            spending: Arc::default(),
            profile: Arc::default(),
            clock: Arc::new(FixedClock::new(datetime!(2026-12-24 17:00 UTC))),
        }
    }
}

impl Fakes {
    pub fn list_budgets(&self) -> ListBudgets {
        ListBudgets {
            budgets: self.budgets.clone(),
            spending: self.spending.clone(),
        }
    }

    pub fn get_start(&self) -> GetStart {
        GetStart {
            profile: self.profile.clone(),
        }
    }

    pub fn create_budget(&self) -> CreateBudget {
        CreateBudget {
            budgets: self.budgets.clone(),
            categories: self.categories.clone(),
            spending: self.spending.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn update_budget(&self) -> UpdateBudget {
        UpdateBudget {
            budgets: self.budgets.clone(),
            spending: self.spending.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn delete_budget(&self) -> DeleteBudget {
        DeleteBudget {
            budgets: self.budgets.clone(),
        }
    }
}
