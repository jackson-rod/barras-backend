//! `FixedExpenses`: what a person spends every month, onboarding's step 5 (BAR-96 spec §3.5;
//! BAR-19 plan S4).

use std::fmt;

use barras_kernel::Currency;
use rust_decimal::Decimal;
use thiserror::Error;

use super::expense_kind::ExpenseKind;
use super::picks::Picks;

/// A person's fixed monthly expenses: their kinds and their total. `Debug` hides the total: an
/// amount a person states is personal data, which no log carries.
#[derive(Clone, PartialEq, Eq)]
pub struct FixedExpenses {
    kinds: Picks<ExpenseKind>,
    currency: Currency,
    total: Decimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum FixedExpensesError {
    #[error("the total is not above zero")]
    TotalNotPositive,
}

impl FixedExpenses {
    pub fn new(
        kinds: Picks<ExpenseKind>,
        currency: Currency,
        total: Decimal,
    ) -> Result<Self, FixedExpensesError> {
        if total <= Decimal::ZERO {
            return Err(FixedExpensesError::TotalNotPositive);
        }
        Ok(Self {
            kinds,
            currency,
            total,
        })
    }

    pub fn kinds(&self) -> &Picks<ExpenseKind> {
        &self.kinds
    }

    pub fn currency(&self) -> Currency {
        self.currency
    }

    pub fn total(&self) -> Decimal {
        self.total
    }
}

impl fmt::Debug for FixedExpenses {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "FixedExpenses {{ kinds: {:?}, currency: {:?}, total: ****** }}",
            self.kinds, self.currency
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds() -> Picks<ExpenseKind> {
        Picks::new(vec![ExpenseKind::Housing, ExpenseKind::Debt]).unwrap()
    }

    #[test]
    fn a_total_not_above_zero_is_refused() {
        for total in [Decimal::ZERO, Decimal::new(-1, 2)] {
            assert_eq!(
                FixedExpenses::new(kinds(), Currency::COP, total),
                Err(FixedExpensesError::TotalNotPositive)
            );
        }
        assert!(!FixedExpensesError::TotalNotPositive.to_string().is_empty());
    }

    #[test]
    fn a_total_above_zero_passes_with_its_kinds_and_currency() {
        let total = Decimal::new(1, 2);
        let expenses = FixedExpenses::new(kinds(), Currency::EUR, total).unwrap();
        assert_eq!(expenses.kinds(), &kinds());
        assert_eq!(
            (expenses.currency(), expenses.total()),
            (Currency::EUR, total)
        );
    }

    #[test]
    fn debug_shows_the_kinds_and_the_currency_and_hides_the_total() {
        let expenses =
            FixedExpenses::new(kinds(), Currency::COP, Decimal::new(123_456_789, 2)).unwrap();

        let shown = format!("{expenses:?}");

        assert!(!shown.contains(|c: char| c.is_ascii_digit()), "{shown}");
        assert!(shown.contains(r#"currency: Currency("COP")"#), "{shown}");
        assert!(
            shown.contains("Housing") && shown.contains("Debt"),
            "{shown}"
        );
        assert!(shown.contains("total: ******"), "{shown}");
    }
}
