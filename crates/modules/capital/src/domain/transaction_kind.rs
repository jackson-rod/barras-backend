//! `TransactionKind`: whether money came in or went out (BAR-43 spec §3.2).

use barras_kernel::fixed_code::FixedCode;

/// Whether a transaction brought money into an account or took it out. A category is of one of the
/// two, and only a transaction of its kind takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransactionKind {
    Income,
    Expense,
}

impl FixedCode for TransactionKind {
    const ALL: &'static [Self] = &[Self::Income, Self::Expense];

    fn code(self) -> &'static str {
        match self {
            Self::Income => "income",
            Self::Expense => "expense",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<TransactionKind>(&["income", "expense"], "transfer");
    }
}
