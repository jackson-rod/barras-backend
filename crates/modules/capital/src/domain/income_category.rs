//! `IncomeCategory`: where an income came from, the categories every person has (BAR-43 spec §3.4).

use barras_kernel::fixed_code::FixedCode;

/// A category of income that Barras offers to everyone. Capital alone validates it, so it lives
/// here, while the expenses' `ExpenseCategory` lives in the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IncomeCategory {
    Salary,
    Freelance,
    Sales,
    Gift,
    Other,
}

impl FixedCode for IncomeCategory {
    const ALL: &'static [Self] = &[
        Self::Salary,
        Self::Freelance,
        Self::Sales,
        Self::Gift,
        Self::Other,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Salary => "salary",
            Self::Freelance => "freelance",
            Self::Sales => "sales",
            Self::Gift => "gift",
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
        assert_catalog::<IncomeCategory>(
            &["salary", "freelance", "sales", "gift", "other"],
            "dividends",
        );
    }
}
