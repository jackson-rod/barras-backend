//! Budgets' ports as `barras-api` wires them (BAR-43 spec §3.6; BAR-45 plan): Postgres keeps a
//! person's limits, on the pools; what they spent, and the categories they made, come from capital,
//! and what they said at the onboarding, from settings.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::BudgetsUseCases;
use barras_adapter_postgres::{BudgetRepository, Pools};
use barras_budgets::application::{
    CreateBudget, DeleteBudget, GetStart, ListBudgets, UpdateBudget,
};
use barras_budgets::domain::budget::{Budget, BudgetChange, BudgetId, NewBudget};
use barras_budgets::domain::errors::BudgetsError;
use barras_budgets::ports::{BudgetStore, DeclaredProfile, ExpenseCategories, Spending};
use barras_kernel::{Clock, SystemClock, UserId};
use time::OffsetDateTime;

use crate::capital::CapitalPorts;
use crate::declared_profile::ProfileInOnboarding;
use crate::expense_categories::ListedCategories;
use crate::settings::SettingsPorts;
use crate::spending::SpentInCapital;

/// Every port budgets' use cases take, and the clock they read.
pub struct BudgetsPorts {
    budgets: Arc<dyn BudgetStore>,
    categories: Arc<dyn ExpenseCategories>,
    spending: Arc<dyn Spending>,
    profile: Arc<dyn DeclaredProfile>,
    clock: Arc<dyn Clock>,
}

impl BudgetsPorts {
    /// The store on `pools`, what was spent and the categories on `capital`'s ports, and the
    /// onboarding on `settings`', at the time `clock` gives: identity's own, in the binary. Nothing connects until one is used.
    pub fn wire(
        pools: &Pools,
        clock: Arc<dyn Clock>,
        capital: &CapitalPorts,
        settings: &SettingsPorts,
    ) -> Self {
        let budgets = Arc::new(BudgetRepository::new(pools));
        Self::on(budgets, clock, capital, settings)
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        let (capital, settings) = (CapitalPorts::offline(), SettingsPorts::offline());
        Self::on(
            Arc::new(Unwired),
            Arc::new(SystemClock),
            &capital,
            &settings,
        )
    }

    fn on(
        budgets: Arc<dyn BudgetStore>,
        clock: Arc<dyn Clock>,
        capital: &CapitalPorts,
        settings: &SettingsPorts,
    ) -> Self {
        Self {
            budgets,
            categories: Arc::new(ListedCategories(capital.list_categories())),
            spending: Arc::new(SpentInCapital(capital.get_spending())),
            profile: Arc::new(ProfileInOnboarding(settings.get_onboarding())),
            clock,
        }
    }

    /// The use cases of the routes of budgets, on these ports.
    pub(crate) fn use_cases(self) -> BudgetsUseCases {
        BudgetsUseCases {
            list: ListBudgets {
                budgets: Arc::clone(&self.budgets),
                spending: Arc::clone(&self.spending),
            },
            start: GetStart {
                profile: self.profile,
            },
            create: CreateBudget {
                budgets: Arc::clone(&self.budgets),
                categories: self.categories,
                spending: Arc::clone(&self.spending),
                clock: Arc::clone(&self.clock),
            },
            update: UpdateBudget {
                budgets: Arc::clone(&self.budgets),
                spending: self.spending,
                clock: self.clock,
            },
            delete: DeleteBudget {
                budgets: self.budgets,
            },
        }
    }
}

/// The store of the offline app: each call answers unavailable.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("budgets is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

fn unavailable() -> BudgetsError {
    BudgetsError::Unavailable(Box::new(Unwired))
}

#[async_trait]
impl BudgetStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<Vec<Budget>, BudgetsError> {
        Err(unavailable())
    }

    async fn create(
        &self,
        _user: UserId,
        _new: NewBudget,
        _at: OffsetDateTime,
    ) -> Result<Budget, BudgetsError> {
        Err(unavailable())
    }

    async fn update(
        &self,
        _user: UserId,
        _id: BudgetId,
        _change: BudgetChange,
        _at: OffsetDateTime,
    ) -> Result<Budget, BudgetsError> {
        Err(unavailable())
    }

    async fn delete(&self, _user: UserId, _id: BudgetId) -> Result<(), BudgetsError> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests {
    use barras_budgets::domain::limit::Limit;
    use barras_budgets::domain::period::Period;
    use barras_kernel::{AppError as _, Currency, Money};

    use super::*;

    #[track_caller]
    fn assert_unavailable<T: fmt::Debug>(answer: Result<T, BudgetsError>) {
        assert_eq!(answer.unwrap_err().code(), BudgetsError::UNAVAILABLE);
    }

    // The store itself, since the use cases that read what was spent first never reach it.
    #[tokio::test]
    async fn every_call_of_the_offline_store_answers_unavailable() {
        let ports = BudgetsPorts::offline();
        let (user, id, at) = (UserId::generate(), BudgetId::generate(), ports.clock.now());
        let (limit, currency) = (
            Limit::new(Money::parse_amount("1").unwrap()).unwrap(),
            Currency::COP,
        );
        let new = NewBudget {
            id,
            category: None,
            period: Period::Month,
            limit,
            currency,
        };
        let change = BudgetChange { limit, currency };
        assert_unavailable(ports.budgets.list(user).await);
        assert_unavailable(ports.budgets.create(user, new, at).await);
        assert_unavailable(ports.budgets.update(user, id, change, at).await);
        assert_unavailable(ports.budgets.delete(user, id).await);
        assert_unavailable(ports.spending.current(user).await);
        assert_unavailable(ports.profile.of(user).await);
    }
}
