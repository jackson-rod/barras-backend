//! `BudgetStart`: what a person's first budgets start from, out of what they said when they signed up
//! (BAR-43 spec §3.7; BAR-45 plan R8).

use barras_kernel::{Currency, ExpenseCategory, Figure};

use crate::domain::limit::Limit;

/// What a person earns each month, net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeclaredIncome {
    pub net: Figure,
    pub currency: Currency,
}

/// What a person said of their money at the onboarding: each answer `None` where they gave none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    pub income: Option<DeclaredIncome>,
    /// How much of the income their plan spends, in whole percent.
    pub spending_percent: Option<u8>,
    /// The categories of the fixed expenses they marked.
    pub fixed_expenses: Option<Vec<ExpenseCategory>>,
}

/// A limit with its currency, for all expenses of a month together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonthlyLimit {
    pub limit: Limit,
    pub currency: Currency,
}

/// Where the form of a first budget starts. It is no budget: the person saves the ones they want.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetStart {
    /// The net income times the part their plan spends. `None` without either, and when that is
    /// nothing, which no limit is.
    pub monthly_limit: Option<MonthlyLimit>,
    /// Without an amount: the person gave the total of their fixed expenses, never each one.
    pub categories: Option<Vec<ExpenseCategory>>,
}

impl BudgetStart {
    pub fn of(declared: Declared) -> Self {
        let income = declared.income.zip(declared.spending_percent);
        Self {
            monthly_limit: income.and_then(|(income, percent)| spent_of(income, percent)),
            categories: declared.fixed_expenses,
        }
    }
}

fn spent_of(income: DeclaredIncome, percent: u8) -> Option<MonthlyLimit> {
    // Cut in thousandths, which the one rounding of money then rounds.
    let thousandths = income.net.thousandths().checked_mul(percent.into())? / 100;
    let limit = Figure::from_thousandths(thousandths).ok()?;
    Some(MonthlyLimit {
        limit: Limit::new(limit.amount()).ok()?,
        currency: income.currency,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::limit::tests::limit;
    use crate::domain::spending::tests::figure;

    fn declared(net: Option<&str>, spending_percent: Option<u8>) -> Declared {
        Declared {
            income: net.map(|net| DeclaredIncome {
                net: figure(net),
                currency: Currency::USD,
            }),
            spending_percent,
            fixed_expenses: None,
        }
    }

    #[test]
    fn the_limit_is_the_part_of_the_income_the_plan_spends_by_the_one_rounding() {
        for (net, percent, expected) in [
            ("1000.00", 60, "600.00"),
            ("999999999999999999.99", 55, "549999999999999999.99"),
            // 0.0055, and ties, which go away from zero.
            ("0.01", 55, "0.01"),
            ("0.10", 55, "0.06"),
            ("0.30", 55, "0.17"),
            ("0.33", 60, "0.20"),
        ] {
            let start = BudgetStart::of(declared(Some(net), Some(percent)));
            let monthly = MonthlyLimit {
                limit: limit(expected),
                currency: Currency::USD,
            };
            assert_eq!(start.monthly_limit, Some(monthly), "{percent} of {net}");
        }
    }

    #[test]
    fn what_onboarding_lacks_is_none_and_so_is_a_limit_of_nothing() {
        for declared in [
            declared(None, None),
            declared(None, Some(60)),
            declared(Some("1000.00"), None),
            declared(Some("1000.00"), Some(0)),
            declared(Some("0.01"), Some(5)),
        ] {
            let start = BudgetStart::of(declared);
            assert_eq!((start.monthly_limit, start.categories), (None, None));
        }
    }

    #[test]
    fn the_categories_are_those_of_the_fixed_expenses() {
        let marked = vec![ExpenseCategory::Housing, ExpenseCategory::Other];
        let start = BudgetStart::of(Declared {
            fixed_expenses: Some(marked.clone()),
            ..declared(None, None)
        });
        assert_eq!(start.categories, Some(marked));
    }

    #[test]
    fn debug_shows_no_money() {
        let declared = declared(Some("1234.56"), Some(50));
        let shown = format!("{declared:?} {:?}", BudgetStart::of(declared.clone()));
        assert!(
            !shown.contains("1234.56") && !shown.contains("617.28"),
            "{shown}"
        );
    }
}
