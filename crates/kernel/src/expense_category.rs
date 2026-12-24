//! `ExpenseCategory`: what an expense was for, the categories every person has (BAR-43 spec §3.4).

use crate::fixed_code::FixedCode;

/// A category of expenses that Barras offers to everyone. It holds each code of settings'
/// `ExpenseKind`, so that what a person answered in onboarding names a category, and two more:
/// `Dining`, which `Groceries` leaves out, and `Leisure`. A person adds their own in capital.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExpenseCategory {
    Housing,
    Utilities,
    Groceries,
    Dining,
    Transport,
    InternetAndPhone,
    Health,
    Education,
    Leisure,
    Debt,
    Subscriptions,
    Insurance,
    Other,
}

impl FixedCode for ExpenseCategory {
    const ALL: &'static [Self] = &[
        Self::Housing,
        Self::Utilities,
        Self::Groceries,
        Self::Dining,
        Self::Transport,
        Self::InternetAndPhone,
        Self::Health,
        Self::Education,
        Self::Leisure,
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
            Self::Dining => "dining",
            Self::Transport => "transport",
            Self::InternetAndPhone => "internet_and_phone",
            Self::Health => "health",
            Self::Education => "education",
            Self::Leisure => "leisure",
            Self::Debt => "debt",
            Self::Subscriptions => "subscriptions",
            Self::Insurance => "insurance",
            Self::Other => "other",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed_code::assert_catalog;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<ExpenseCategory>(
            &[
                "housing",
                "utilities",
                "groceries",
                "dining",
                "transport",
                "internet_and_phone",
                "health",
                "education",
                "leisure",
                "debt",
                "subscriptions",
                "insurance",
                "other",
            ],
            "pets",
        );
    }
}
