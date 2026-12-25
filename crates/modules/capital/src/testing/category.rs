//! The fake of `CategoryStore`.

use std::sync::Mutex;

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use super::{Outage, lock};
use crate::domain::category::{Category, CategoryId, NewCategory};
use crate::domain::category_choice::CategoryChoice;
use crate::domain::errors::CapitalError;
use crate::domain::limits;
use crate::domain::name::Name;
use crate::domain::transaction_kind::TransactionKind;
use crate::ports::CategoryStore;

/// A category with its person, as the table `categories` keeps it.
#[derive(Debug)]
struct CategoryRow {
    user: UserId,
    category: Category,
}

impl CategoryRow {
    fn is_active_of(&self, user: UserId) -> bool {
        self.user == user && !self.category.is_archived()
    }
}

/// The person's active category with that id, as a write finds it.
fn active_category(
    rows: &mut [CategoryRow],
    user: UserId,
    id: CategoryId,
) -> Result<&mut Category, CapitalError> {
    rows.iter_mut()
        .find(|row| row.is_active_of(user) && row.category.id == id)
        .map(|row| &mut row.category)
        .ok_or(CapitalError::CategoryNotFound)
}

/// Refuses a name that an active category of the person's and of `kind`, other than `id`, has in
/// any case, as the table's unique index does.
fn check_name(
    rows: &[CategoryRow],
    user: UserId,
    id: CategoryId,
    kind: TransactionKind,
    name: &Name,
) -> Result<(), CapitalError> {
    let folded = name.as_str().to_lowercase();
    let taken = rows
        .iter()
        .filter(|row| row.is_active_of(user))
        .map(|row| &row.category)
        .filter(|category| category.id != id && category.kind == kind)
        .any(|category| category.name.as_str().to_lowercase() == folded);
    if taken {
        Err(CapitalError::CategoryNameTaken)
    } else {
        Ok(())
    }
}

/// Every person's own categories, archived ones included.
#[derive(Debug, Default)]
pub struct FakeCategoryStore {
    rows: Mutex<Vec<CategoryRow>>,
    pub outage: Outage,
}

impl FakeCategoryStore {
    /// Whether the person made the category, archived since or not.
    pub(super) fn has(&self, user: UserId, id: CategoryId) -> bool {
        let rows = lock(&self.rows);
        rows.iter()
            .any(|row| row.user == user && row.category.id == id)
    }

    /// Refuses an own category that a transaction may not take anew.
    pub(super) fn check(&self, user: UserId, category: CategoryChoice) -> Result<(), CapitalError> {
        match category {
            CategoryChoice::Default(_) => Ok(()),
            CategoryChoice::Own { id, kind } if self.offers(user, id, kind) => Ok(()),
            CategoryChoice::Own { .. } => Err(CapitalError::CategoryNotFound),
        }
    }

    /// Whether a transaction of `kind` may take the category anew.
    pub(super) fn offers(&self, user: UserId, id: CategoryId, kind: TransactionKind) -> bool {
        let mut rows = lock(&self.rows);
        active_category(&mut rows, user, id).is_ok_and(|category| category.kind == kind)
    }
}

#[async_trait]
impl CategoryStore for FakeCategoryStore {
    async fn list(&self, user: UserId) -> Result<Vec<Category>, CapitalError> {
        self.outage.check()?;
        let mut categories: Vec<Category> = lock(&self.rows)
            .iter()
            .filter(|row| row.user == user)
            .map(|row| row.category.clone())
            .collect();
        categories.sort_by_key(|category| (category.created_at, category.id));
        Ok(categories)
    }

    async fn create(
        &self,
        user: UserId,
        new: NewCategory,
        at: OffsetDateTime,
    ) -> Result<Category, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let own = || rows.iter().filter(|row| row.user == user);
        let active = own().filter(|row| row.is_active_of(user)).count();
        limits::may_add_category(active, own().count())?;
        check_name(&rows, user, new.id, new.kind, &new.name)?;
        let category = new.open(at);
        rows.push(CategoryRow {
            user,
            category: category.clone(),
        });
        Ok(category)
    }

    async fn rename(
        &self,
        user: UserId,
        id: CategoryId,
        name: Name,
        at: OffsetDateTime,
    ) -> Result<Category, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let kind = active_category(&mut rows, user, id)?.kind;
        check_name(&rows, user, id, kind, &name)?;
        let category = active_category(&mut rows, user, id)?;
        category.name = name;
        category.updated_at = at;
        Ok(category.clone())
    }

    async fn archive(
        &self,
        user: UserId,
        id: CategoryId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        self.outage.check()?;
        active_category(&mut lock(&self.rows), user, id)?.archived_at = Some(at);
        Ok(())
    }
}
