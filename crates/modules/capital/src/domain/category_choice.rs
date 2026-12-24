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

/// A category every person has or one of the person's own: never both, never neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CategoryChoice {
    Default(DefaultCategory),
    Own(CategoryId),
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
}
