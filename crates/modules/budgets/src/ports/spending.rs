//! `Spending`, where what a person spent comes from (BAR-43 spec §3.6; BAR-45 plan R2). Capital
//! knows it, so the composition root bridges the two.

use async_trait::async_trait;
use barras_kernel::UserId;

use crate::domain::errors::BudgetsError;
use crate::domain::spending::CurrentSpending;

/// What a person spent lately. Every failure is `Unavailable`.
#[async_trait]
pub trait Spending: Send + Sync {
    /// The person's expenses of the current month and the current week of their time zone, in every
    /// offered currency at once.
    async fn current(&self, user: UserId) -> Result<CurrentSpending, BudgetsError>;
}
