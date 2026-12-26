//! `CategoryChoice`: the category a transaction names (BAR-43 spec §3.4; BAR-44 plan R11).

use barras_kernel::ExpenseCategory;
use barras_kernel::fixed_code::{self, CodeError, FixedCode};

use crate::domain::category::CategoryId;
use crate::domain::income_category::IncomeCategory;
use crate::domain::transaction_kind::TransactionKind;

/// A category every person has. Both catalogs hold the code `other`, so a code means nothing
/// without its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DefaultCategory {
    Income(IncomeCategory),
    Expense(ExpenseCategory),
}

/// A category every person has or one of the person's own: never both, never neither. It carries its
/// kind, which is the transaction's, so that no transaction has a category of the other one. Whether
/// an own category is of the kind said here is the store's to check, as it is that it exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CategoryChoice {
    Default(DefaultCategory),
    Own {
        id: CategoryId,
        kind: TransactionKind,
    },
}

/// A category named without a kind: those a list of transactions keeps to, and the one a repetition
/// changes to, whose kind is the repetition's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CategoryFilter {
    /// A code of a default category, of either kind: `other` is of both.
    Code(&'static str),
    /// One of the person's own, an archived one included.
    Own(CategoryId),
}

impl CategoryChoice {
    pub fn kind(self) -> TransactionKind {
        match self {
            Self::Default(category) => category.kind(),
            Self::Own { kind, .. } => kind,
        }
    }
}

impl CategoryFilter {
    /// Reads a code of the catalog of `kind`, or of either one without a kind.
    pub fn code(kind: Option<TransactionKind>, code: &str) -> Result<Self, CodeError> {
        let read = |kind| DefaultCategory::read(kind, code).map(|found| Self::Code(found.code()));
        match kind {
            Some(kind) => read(kind),
            None => read(TransactionKind::Income).or_else(|_| read(TransactionKind::Expense)),
        }
    }

    /// The category of `kind` it names, or none for a code the catalog of `kind` lacks.
    pub fn of_kind(self, kind: TransactionKind) -> Option<CategoryChoice> {
        match self {
            Self::Code(code) => {
                let category = DefaultCategory::read(kind, code).ok();
                category.map(CategoryChoice::Default)
            }
            Self::Own(id) => Some(CategoryChoice::Own { id, kind }),
        }
    }

    pub fn takes(self, category: CategoryChoice) -> bool {
        match (self, category) {
            (Self::Code(code), CategoryChoice::Default(category)) => category.code() == code,
            (Self::Own(wanted), CategoryChoice::Own { id, .. }) => id == wanted,
            _ => false,
        }
    }
}

impl DefaultCategory {
    /// Reads a code of `kind`'s catalog, a retired one included, as a stored one is read.
    pub fn read(kind: TransactionKind, code: &str) -> Result<Self, CodeError> {
        match kind {
            TransactionKind::Income => fixed_code::read(code).map(Self::Income),
            TransactionKind::Expense => fixed_code::read(code).map(Self::Expense),
        }
    }

    pub fn kind(self) -> TransactionKind {
        match self {
            Self::Income(_) => TransactionKind::Income,
            Self::Expense(_) => TransactionKind::Expense,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Income(category) => category.code(),
            Self::Expense(category) => category.code(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_code_reads_back_as_its_category_of_its_kind() {
        let income = IncomeCategory::ALL.iter().copied();
        let expense = ExpenseCategory::ALL.iter().copied();
        let every: Vec<DefaultCategory> = income
            .map(DefaultCategory::Income)
            .chain(expense.map(DefaultCategory::Expense))
            .collect();
        assert_eq!(every.len(), 18);
        for category in every {
            let read = DefaultCategory::read(category.kind(), category.code());
            assert_eq!(read, Ok(category));
        }
    }

    #[test]
    fn a_code_both_kinds_have_is_the_one_of_the_kind_given() {
        for (kind, category) in [
            (
                TransactionKind::Income,
                DefaultCategory::Income(IncomeCategory::Other),
            ),
            (
                TransactionKind::Expense,
                DefaultCategory::Expense(ExpenseCategory::Other),
            ),
        ] {
            assert_eq!(DefaultCategory::read(kind, "other"), Ok(category));
            assert_eq!((category.kind(), category.code()), (kind, "other"));
        }
    }

    #[test]
    fn a_code_of_the_other_kind_is_unknown() {
        for (kind, code) in [
            (TransactionKind::Income, "groceries"),
            (TransactionKind::Expense, "salary"),
        ] {
            assert_eq!(DefaultCategory::read(kind, code), Err(CodeError::Unknown));
        }
    }

    #[test]
    fn a_choice_is_of_the_kind_of_its_category() {
        for kind in [TransactionKind::Income, TransactionKind::Expense] {
            let default = DefaultCategory::read(kind, "other").unwrap();
            assert_eq!(CategoryChoice::Default(default).kind(), kind);
            let id = CategoryId::generate();
            assert_eq!(CategoryChoice::Own { id, kind }.kind(), kind);
        }
    }

    #[test]
    fn a_filter_reads_a_code_of_its_kind_or_of_either() {
        let income = Some(TransactionKind::Income);
        let expense = Some(TransactionKind::Expense);
        for (kind, code, read) in [
            (None, "salary", true),
            (None, "groceries", true),
            (None, "Mascotas", false),
            (income, "salary", true),
            (income, "groceries", false),
            (expense, "groceries", true),
            (expense, "salary", false),
        ] {
            let filter = CategoryFilter::code(kind, code).ok();
            let expected = match (read, filter) {
                (true, Some(CategoryFilter::Code(found))) => found == code,
                (read, filter) => !read && filter.is_none(),
            };
            assert!(expected, "{kind:?} {code}");
        }
    }

    #[test]
    fn a_filter_takes_its_code_in_both_kinds_and_its_own_category_alone() {
        let kinds = [TransactionKind::Income, TransactionKind::Expense];
        let others = kinds
            .map(|kind| CategoryChoice::Default(DefaultCategory::read(kind, "other").unwrap()));
        let id = CategoryId::generate();
        let own = CategoryChoice::Own {
            id,
            kind: TransactionKind::Expense,
        };
        let by_code = CategoryFilter::code(None, "other").unwrap();
        assert!(others.into_iter().all(|other| by_code.takes(other)));
        assert!(!by_code.takes(own));
        assert!(!CategoryFilter::Code("salary").takes(others[0]));
        assert!(CategoryFilter::Own(id).takes(own));
        assert!(!CategoryFilter::Own(CategoryId::generate()).takes(own));
        assert!(!CategoryFilter::Own(id).takes(others[1]));
    }
}
