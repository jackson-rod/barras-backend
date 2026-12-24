//! `ExpenseCategories`, which says what own categories a budget may be on (BAR-43 spec §3.6; BAR-45
//! plan R6). Capital keeps them, so the composition root bridges the two.

use async_trait::async_trait;
use barras_kernel::UserId;

use crate::domain::budget::CategoryId;
use crate::domain::errors::BudgetsError;

/// The categories of expenses a person made. Every failure is `Unavailable`.
#[async_trait]
pub trait ExpenseCategories: Send + Sync {
    /// Whether `id` is a category of the person's own, of expenses and active.
    async fn takes_budget(&self, user: UserId, id: CategoryId) -> Result<bool, BudgetsError>;
}
