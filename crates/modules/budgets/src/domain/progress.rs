//! `Progress`: how a budget is going in its current period (BAR-43 spec §3.6; BAR-45 plan R4).

use barras_kernel::{Currency, Figure};

use crate::domain::budget::Budget;
use crate::domain::spending::{CurrentSpending, PeriodSpent};

/// The hundred of a percent, with the thousand of its thousandths.
const PERCENT_THOUSANDTHS: i128 = 100 * 1_000;

/// Some expenses in a currency without a rate on their day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unconverted {
    pub currency: Currency,
    pub amount: Figure,
}

/// What was spent against a budget's limit, in the budget's currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub spent: Figure,
    /// Below 0 once the limit is passed.
    pub remaining: Figure,
    /// What was spent over the limit, times 100: at two places, rounded as money is, so 100 may be
    /// just under the limit, on it or just past it. The sign of `remaining` tells.
    pub percent: Figure,
    /// The expenses of the budget that `spent` does not count, one per currency, each in its own.
    pub unconverted: Vec<Unconverted>,
}

/// A budget with its progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredBudget {
    pub budget: Budget,
    /// `None` when the budget's currency lacks a rate that its period needs, since a part would be
    /// missing, or when no figure holds one of its numbers.
    pub progress: Option<Progress>,
}

impl MeasuredBudget {
    pub fn of(budget: Budget, spending: &CurrentSpending) -> Self {
        let progress = Progress::of(&budget, spending.of(budget.period));
        Self { budget, progress }
    }
}

impl Progress {
    fn of(budget: &Budget, period: &PeriodSpent) -> Option<Self> {
        let mut converted = period.converted.iter();
        let shown = converted.find(|spent| spent.currency == budget.currency)?;
        let spent = shown.on(budget.category);
        let limit = Figure::from(budget.limit);
        Some(Self {
            spent,
            remaining: limit.checked_sub(spent).ok()?,
            percent: percent(spent, limit)?,
            unconverted: unconverted(budget, period),
        })
    }
}

/// Cut in thousandths, which never changes how the one rounding rounds it: a tie goes away from
/// zero, so the third decimal decides alone. A limit is over 0.
fn percent(spent: Figure, limit: Figure) -> Option<Figure> {
    let scaled = spent.thousandths().checked_mul(PERCENT_THOUSANDTHS)?;
    let thousandths = scaled.checked_div(limit.thousandths())?;
    Figure::from_thousandths(thousandths).ok()
}

fn unconverted(budget: &Budget, period: &PeriodSpent) -> Vec<Unconverted> {
    let left_out = period.unconverted.iter().map(|spent| Unconverted {
        currency: spent.currency,
        amount: spent.on(budget.category),
    });
    left_out.filter(|left| left.amount > Figure::ZERO).collect()
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;
    use time::macros::{date, datetime};

    use super::*;
    use crate::domain::budget::{BudgetCategory, BudgetId, NewBudget};
    use crate::domain::limit::tests::limit;
    use crate::domain::period::Period;
    use crate::domain::spending::CurrencySpent;
    use crate::domain::spending::tests::{DINING, GROCERIES, figure, spent};

    fn budget(category: Option<BudgetCategory>, most: &str, currency: Currency) -> Budget {
        let new = NewBudget {
            id: BudgetId::generate(),
            category,
            period: Period::Month,
            limit: limit(most),
            currency,
        };
        new.open(datetime!(2026-12-24 12:00 UTC))
    }

    fn december(converted: Vec<CurrencySpent>, unconverted: Vec<CurrencySpent>) -> PeriodSpent {
        PeriodSpent {
            first: date!(2026 - 12 - 01),
            last: date!(2026 - 12 - 31),
            converted,
            unconverted,
        }
    }

    /// The spent, the remaining and the percent of a budget in pesos on groceries.
    fn measured(most: &str, groceries: &str) -> (String, String, String) {
        let period = december(
            vec![spent(Currency::COP, &[(GROCERIES, groceries)])],
            vec![],
        );
        let budget = budget(Some(GROCERIES), most, Currency::COP);
        let progress = Progress::of(&budget, &period).unwrap();
        let text = |figure: Figure| figure.amount().to_string();
        (
            text(progress.spent),
            text(progress.remaining),
            text(progress.percent),
        )
    }

    #[test]
    fn the_limit_unmet_met_and_passed() {
        for (most, groceries, remaining, percent) in [
            ("100.00", "0.00", "100.00", "0.00"),
            ("100.00", "99.99", "0.01", "99.99"),
            ("100.00", "100.00", "0.00", "100.00"),
            ("100.00", "100.01", "-0.01", "100.01"),
            ("0.01", "3.00", "-2.99", "30000.00"),
            // Rounded to 100 on both sides of the limit, which `remaining` alone tells apart.
            ("3500000.00", "3500100.00", "-100.00", "100.00"),
            ("3500000.00", "3499900.00", "100.00", "100.00"),
        ] {
            let expected = (groceries.into(), remaining.into(), percent.into());
            assert_eq!(measured(most, groceries), expected);
        }
    }

    #[test]
    fn the_percent_has_the_one_rounding_of_money() {
        for (most, groceries, percent) in [
            // A third, two thirds, and ties, which go away from zero.
            ("3.00", "1.00", "33.33"),
            ("3.00", "2.00", "66.67"),
            ("80.00", "0.01", "0.01"),
            ("200.00", "0.01", "0.01"),
            ("200.00", "0.03", "0.02"),
            // Just under a tie, past the digits that a `Decimal` division keeps.
            ("200000000000000000.01", "10000000000000.00", "0.00"),
            ("199999999999999999.99", "10000000000000.00", "0.01"),
        ] {
            assert_eq!(
                measured(most, groceries).2,
                percent,
                "{groceries} of {most}"
            );
        }
    }

    #[test]
    fn a_total_counts_every_category_and_a_category_its_own() {
        let period = december(
            vec![spent(
                Currency::COP,
                &[(GROCERIES, "30.00"), (DINING, "20.00")],
            )],
            vec![
                spent(Currency::VES, &[(DINING, "7.00")]),
                spent(Currency::EUR, &[]),
            ],
        );
        let of = |category| {
            let budget = budget(category, "100.00", Currency::COP);
            Progress::of(&budget, &period).unwrap()
        };
        let left_out = vec![Unconverted {
            currency: Currency::VES,
            amount: figure("7.00"),
        }];
        let (total, dining, groceries) = (of(None), of(Some(DINING)), of(Some(GROCERIES)));
        assert_eq!(total.spent, figure("50.00"));
        assert_eq!(total.unconverted, left_out);
        assert_eq!(dining.spent, figure("20.00"));
        assert_eq!(dining.unconverted, left_out);
        assert_eq!(groceries.spent, figure("30.00"));
        assert_eq!(groceries.unconverted, vec![]);
    }

    #[test]
    fn a_budget_whose_currency_lacks_a_rate_has_no_progress() {
        let period = december(vec![spent(Currency::COP, &[])], vec![]);
        let budget = budget(None, "100.00", Currency::USD);
        assert_eq!(Progress::of(&budget, &period), None);
    }

    #[test]
    fn a_percent_no_figure_holds_is_no_progress() {
        let fortune = "79228162514264337593543950.33";
        let period = december(vec![spent(Currency::COP, &[(DINING, fortune)])], vec![]);
        let budget = budget(None, "0.01", Currency::COP);
        assert_eq!(Progress::of(&budget, &period), None);
    }

    #[test]
    fn debug_shows_no_money() {
        let period = december(vec![spent(Currency::COP, &[(DINING, "41.00")])], vec![]);
        let budget = budget(None, "82.00", Currency::COP);
        let progress = Progress::of(&budget, &period).unwrap();
        let shown = format!("{budget:?} {period:?} {progress:?}");
        for money in ["41.00", "82.00", "50.00"] {
            assert!(!shown.contains(money), "{shown}");
        }
        assert!(shown.contains("******"));
    }
}
