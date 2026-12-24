//! What a person spent in the current month and the current week, as budgets reads it through its
//! port (BAR-43 spec §3.6; BAR-45 plan R2).

use barras_kernel::{Currency, Figure};
use time::Date;

use crate::domain::budget::BudgetCategory;
use crate::domain::period::Period;

/// What was spent on one category, over 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategorySpent {
    pub category: BudgetCategory,
    pub amount: Figure,
}

/// What was spent, in one currency. The categories add up to the total.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrencySpent {
    pub currency: Currency,
    pub total: Figure,
    pub by_category: Vec<CategorySpent>,
}

/// What was spent in a period, from its first day to its last in the person's time zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodSpent {
    pub first: Date,
    pub last: Date,
    /// The same expenses in each currency that has every rate they need.
    pub converted: Vec<CurrencySpent>,
    /// The expenses whose own currency had no rate on their day, which `converted` does not count,
    /// each in that currency.
    pub unconverted: Vec<CurrencySpent>,
}

/// Whom a rate is owed to, as the screen that shows a figure made of it must say (ADR-0012).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribution {
    /// The source, named as it asks to be.
    pub source: &'static str,
    /// The sentence to show beside the figures.
    pub text: &'static str,
    /// The page the attribution links to.
    pub link: &'static str,
}

/// What was spent in the current month and the current week.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentSpending {
    pub month: PeriodSpent,
    pub week: PeriodSpent,
    /// Whom the rates of both are owed to, each once.
    pub sources: Vec<Attribution>,
}

impl CurrencySpent {
    /// What was spent on `category`, or on everything without one.
    pub fn on(&self, category: Option<BudgetCategory>) -> Figure {
        let Some(category) = category else {
            return self.total;
        };
        let spent = self.by_category.iter();
        let mut spent = spent.filter(|spent| spent.category == category);
        spent.next().map_or(Figure::ZERO, |spent| spent.amount)
    }
}

impl CurrentSpending {
    pub fn of(&self, period: Period) -> &PeriodSpent {
        match period {
            Period::Month => &self.month,
            Period::Week => &self.week,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use barras_kernel::ExpenseCategory;
    use rust_decimal::Decimal;
    use time::macros::date;

    use super::*;
    use crate::domain::budget::CategoryId;

    pub(crate) const GROCERIES: BudgetCategory =
        BudgetCategory::Default(ExpenseCategory::Groceries);
    pub(crate) const DINING: BudgetCategory = BudgetCategory::Default(ExpenseCategory::Dining);

    /// A figure written as the wire writes it.
    pub(crate) fn figure(text: &str) -> Figure {
        Figure::of_sum(Decimal::from_str_exact(text).unwrap()).unwrap()
    }

    /// What was spent in `currency`, by category, with its total.
    pub(crate) fn spent(currency: Currency, parts: &[(BudgetCategory, &str)]) -> CurrencySpent {
        let by_category: Vec<CategorySpent> = parts
            .iter()
            .map(|(category, amount)| CategorySpent {
                category: *category,
                amount: figure(amount),
            })
            .collect();
        let amounts = by_category.iter().map(|spent| spent.amount);
        let total = amounts.fold(Figure::ZERO, |sum, amount| sum.checked_add(amount).unwrap());
        CurrencySpent {
            currency,
            total,
            by_category,
        }
    }

    #[test]
    fn a_category_with_no_expense_is_zero_and_no_category_is_the_total() {
        let spent = spent(Currency::COP, &[(GROCERIES, "30.00"), (DINING, "12.50")]);
        let own = BudgetCategory::Own(CategoryId::generate());
        for (category, expected) in [
            (Some(GROCERIES), "30.00"),
            (Some(DINING), "12.50"),
            (Some(own), "0.00"),
            (None, "42.50"),
        ] {
            assert_eq!(spent.on(category), figure(expected));
        }
    }

    #[test]
    fn each_period_reads_its_own_days() {
        let period = |first, last| PeriodSpent {
            first,
            last,
            converted: vec![],
            unconverted: vec![],
        };
        let spending = CurrentSpending {
            month: period(date!(2026 - 12 - 01), date!(2026 - 12 - 31)),
            week: period(date!(2026 - 12 - 21), date!(2026 - 12 - 27)),
            sources: vec![],
        };
        assert_eq!(spending.of(Period::Month), &spending.month);
        assert_eq!(spending.of(Period::Week), &spending.week);
    }
}
