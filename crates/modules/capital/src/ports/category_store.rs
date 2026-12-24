//! `CategoryStore`, where the categories a person made live (BAR-43 spec §3.4).

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::category::{Category, CategoryId, NewCategory};
use crate::domain::errors::CapitalError;
use crate::domain::name::Name;

/// The categories of a person's own. Each write is one step (ADR-0039) and happens at `at`, the
/// time the use case read from the kernel's `Clock`. A write on a category of another person, on
/// an archived one or on none at all is `CategoryNotFound`, alike; every failure of the store is
/// `Unavailable`. Two names are one when their lower-case forms are, by Unicode's full mapping,
/// and only an active category holds its name, among the person's of its kind.
#[async_trait]
pub trait CategoryStore: Send + Sync {
    /// Every category the person made, archived ones included, oldest first, then by id.
    async fn list(&self, user: UserId) -> Result<Vec<Category>, CapitalError>;

    /// Counts the person's categories, the active ones and all, decides with
    /// `limits::may_add_category`, then creates the category, unless its name is taken, and answers
    /// it.
    async fn create(
        &self,
        user: UserId,
        new: NewCategory,
        at: OffsetDateTime,
    ) -> Result<Category, CapitalError>;

    /// Renames the person's active category, unless another holds the name, and answers it.
    async fn rename(
        &self,
        user: UserId,
        id: CategoryId,
        name: Name,
        at: OffsetDateTime,
    ) -> Result<Category, CapitalError>;

    /// Archives the person's active category, its row locked, so that a transaction that takes the
    /// category meanwhile either comes first or finds it archived (BAR-44 plan R11).
    async fn archive(
        &self,
        user: UserId,
        id: CategoryId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError>;
}
