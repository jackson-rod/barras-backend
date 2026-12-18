//! `ExpenseKind`: the kinds of a person's fixed expenses, onboarding's step 5 (BAR-96 spec
//! §3.6).

use barras_kernel::fixed_code::FixedCode;

/// A kind of fixed expense. Later, a person's budget categories start from these codes
/// (C-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExpenseKind {
    Housing,
    Utilities,
    Groceries,
    Transport,
    InternetAndPhone,
    Health,
    Education,
    Debt,
    Subscriptions,
    Insurance,
    Other,
}

impl FixedCode for ExpenseKind {
    const ALL: &'static [Self] = &[
        Self::Housing,
        Self::Utilities,
        Self::Groceries,
        Self::Transport,
        Self::InternetAndPhone,
        Self::Health,
        Self::Education,
        Self::Debt,
        Self::Subscriptions,
        Self::Insurance,
        Self::Other,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Housing => "housing",
            Self::Utilities => "utilities",
            Self::Groceries => "groceries",
            Self::Transport => "transport",
            Self::InternetAndPhone => "internet_and_phone",
            Self::Health => "health",
            Self::Education => "education",
            Self::Debt => "debt",
            Self::Subscriptions => "subscriptions",
            Self::Insurance => "insurance",
            Self::Other => "other",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<ExpenseKind>(
            &[
                "housing",
                "utilities",
                "groceries",
                "transport",
                "internet_and_phone",
                "health",
                "education",
                "debt",
                "subscriptions",
                "insurance",
                "other",
            ],
            "pets",
        );
    }
}
