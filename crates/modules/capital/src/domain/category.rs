//! `Category`: a category a person made, beside the ones everyone has (BAR-43 spec §3.4).

use barras_kernel::define_id;
use time::OffsetDateTime;

use crate::domain::name::Name;
use crate::domain::transaction_kind::TransactionKind;

define_id!(
    /// Identifies a category of a person's own.
    CategoryId
);

/// A category of a person's own. It is never deleted, since its transactions keep it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub id: CategoryId,
    /// Fixed once the category is created.
    pub kind: TransactionKind,
    pub name: Name,
    /// `None` while it is active. An archived one takes no new transaction and never changes
    /// again, and its name is free.
    pub archived_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// A category to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCategory {
    pub id: CategoryId,
    pub kind: TransactionKind,
    pub name: Name,
}

impl NewCategory {
    /// The category as it stands once created at `at`.
    pub fn open(self, at: OffsetDateTime) -> Category {
        Category {
            id: self.id,
            kind: self.kind,
            name: self.name,
            archived_at: None,
            created_at: at,
            updated_at: at,
        }
    }
}

impl Category {
    pub fn is_archived(&self) -> bool {
        self.archived_at.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened() -> Category {
        NewCategory {
            id: CategoryId::generate(),
            kind: TransactionKind::Expense,
            name: Name::parse("Mascotas").unwrap(),
        }
        .open(OffsetDateTime::UNIX_EPOCH)
    }

    #[test]
    fn a_category_opens_active_created_and_changed_at_once() {
        let category = opened();
        assert!(!category.is_archived());
        assert_eq!(category.created_at, OffsetDateTime::UNIX_EPOCH);
        assert_eq!(category.updated_at, OffsetDateTime::UNIX_EPOCH);
    }

    #[test]
    fn a_category_with_an_archive_time_is_archived() {
        let archived = Category {
            archived_at: Some(OffsetDateTime::UNIX_EPOCH),
            ..opened()
        };
        assert!(archived.is_archived());
    }

    #[test]
    fn debug_hides_the_name() {
        let shown = format!("{:?}", opened());
        assert!(shown.contains("******"), "{shown}");
        assert!(!shown.contains("Mascotas"), "{shown}");
    }
}
