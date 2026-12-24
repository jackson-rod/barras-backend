//! `BudgetStore`, where a person's budgets are kept (BAR-43 spec §3.6, §3.15).

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::budget::{Budget, BudgetChange, BudgetId, NewBudget};
use crate::domain::errors::BudgetsError;

/// A person's budgets. Every method takes the person's id, so that no one reaches another's, and
/// every time it writes is the one it is given. A failure of the store is `Unavailable`.
#[async_trait]
pub trait BudgetStore: Send + Sync {
    /// The person's budgets, oldest first, then by id.
    async fn list(&self, user: UserId) -> Result<Vec<Budget>, BudgetsError>;

    /// Keeps the budget as `new` opens at `at`. `BudgetExists` when the person has one on its
    /// category and period, or on its period for all expenses, two creates at once included.
    async fn create(
        &self,
        user: UserId,
        new: NewBudget,
        at: OffsetDateTime,
    ) -> Result<Budget, BudgetsError>;

    /// Changes the budget at `at`. `BudgetNotFound` when the person has none of that id.
    async fn update(
        &self,
        user: UserId,
        id: BudgetId,
        change: BudgetChange,
        at: OffsetDateTime,
    ) -> Result<Budget, BudgetsError>;

    /// Deletes the budget for good. `BudgetNotFound` when the person has none of that id.
    async fn delete(&self, user: UserId, id: BudgetId) -> Result<(), BudgetsError>;
}
