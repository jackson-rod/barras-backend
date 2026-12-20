//! `ListOptions`: every list a person picks from, for onboarding and the menu (BAR-96 spec §3.6,
//! §3.14; BAR-19 plan S7, S11; BAR-97 spec §3.13).

use barras_kernel::currencies::CURRENCIES;
use barras_kernel::fixed_code::offered;
use barras_kernel::{Currency, Institution};

use crate::domain::budget_plan::BudgetPlan;
use crate::domain::crypto::Crypto;
use crate::domain::currencies::DEFAULT_DISPLAY_CURRENCY;
use crate::domain::expense_kind::ExpenseKind;
use crate::domain::goal::Goal;
use crate::domain::home_period::HomePeriod;
use crate::domain::language::Language;
use crate::domain::stock_interest::StockInterest;
use crate::domain::tour::Tour;

/// The lists, each in the order the app shows it, without the codes Barras has retired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub currencies: Vec<Currency>,
    pub default_display_currency: Currency,
    pub cryptos: Vec<Crypto>,
    pub stock_interests: Vec<StockInterest>,
    pub institutions: Vec<Institution>,
    pub expense_kinds: Vec<ExpenseKind>,
    pub budget_plans: Vec<BudgetPlan>,
    pub goals: Vec<Goal>,
    pub languages: Vec<Language>,
    pub home_periods: Vec<HomePeriod>,
    pub tours: Vec<Tour>,
}

/// Answers the catalogs, which live in code, so it reads no store and cannot fail.
pub struct ListOptions;

impl ListOptions {
    pub fn execute(&self) -> Options {
        Options {
            currencies: CURRENCIES.to_vec(),
            default_display_currency: DEFAULT_DISPLAY_CURRENCY,
            cryptos: offered(),
            stock_interests: offered(),
            institutions: offered(),
            expense_kinds: offered(),
            budget_plans: offered(),
            goals: offered(),
            languages: offered(),
            home_periods: offered(),
            tours: offered(),
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::FixedCode;

    use super::*;

    fn codes<T: FixedCode>(items: &[T]) -> Vec<&'static str> {
        items.iter().map(|item| item.code()).collect()
    }

    #[test]
    fn answers_the_currencies_and_the_default() {
        let options = ListOptions.execute();

        assert_eq!(
            options.currencies,
            vec![Currency::COP, Currency::USD, Currency::EUR, Currency::VES]
        );
        assert_eq!(options.default_display_currency, Currency::USD);
    }

    // No code is retired yet, so each list is its whole catalog; `offered`'s own tests show that
    // a retired code is left out.
    #[test]
    fn answers_every_catalog_in_order_without_the_retired_codes() {
        let options = ListOptions.execute();

        assert_eq!(options.cryptos, offered::<Crypto>());
        assert_eq!(codes(&options.cryptos), codes(Crypto::ALL));
        assert_eq!(options.stock_interests, offered::<StockInterest>());
        assert_eq!(codes(&options.stock_interests), codes(StockInterest::ALL));
        assert_eq!(options.institutions, offered::<Institution>());
        assert_eq!(codes(&options.institutions), codes(Institution::ALL));
        assert_eq!(options.expense_kinds, offered::<ExpenseKind>());
        assert_eq!(codes(&options.expense_kinds), codes(ExpenseKind::ALL));
        assert_eq!(options.budget_plans, offered::<BudgetPlan>());
        assert_eq!(codes(&options.budget_plans), codes(BudgetPlan::ALL));
        assert_eq!(options.goals, offered::<Goal>());
        assert_eq!(codes(&options.goals), codes(Goal::ALL));
        assert_eq!(options.languages, offered::<Language>());
        assert_eq!(codes(&options.languages), codes(Language::ALL));
        assert_eq!(options.home_periods, offered::<HomePeriod>());
        assert_eq!(codes(&options.home_periods), codes(HomePeriod::ALL));
        assert_eq!(options.tours, offered::<Tour>());
        assert_eq!(codes(&options.tours), codes(Tour::ALL));
    }
}
