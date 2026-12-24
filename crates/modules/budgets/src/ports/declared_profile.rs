//! `DeclaredProfile`, where a person's answers to the onboarding come from (BAR-43 spec §3.7; BAR-45
//! plan R8). Settings keeps them, so the composition root bridges the two.

use async_trait::async_trait;
use barras_kernel::UserId;

use crate::domain::errors::BudgetsError;
use crate::domain::start::Declared;

/// What a person said of their income, their plan and their fixed expenses. Every failure is
/// `Unavailable`.
#[async_trait]
pub trait DeclaredProfile: Send + Sync {
    /// The person's answers, each `None` where they gave none.
    async fn of(&self, user: UserId) -> Result<Declared, BudgetsError>;
}
