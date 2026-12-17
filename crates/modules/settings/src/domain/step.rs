//! `Step` and `StepAnswer`: onboarding's seven steps and the answers to steps 2 to 7 (BAR-96
//! spec §3.5; BAR-19 plan S4).

use barras_kernel::Currency;

use super::crypto::Crypto;
use super::fixed_expenses::FixedExpenses;
use super::income::Income;
use super::institution::Institution;
use super::picks::{Goals, Picks};
use super::plan_choice::PlanChoice;
use super::stock_interest::StockInterest;

/// A step of onboarding, numbered as the app shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Step {
    Name = 1,
    Preferences,
    Institutions,
    Income,
    FixedExpenses,
    BudgetPlan,
    Goals,
}

impl Step {
    pub const ALL: [Self; 7] = [
        Self::Name,
        Self::Preferences,
        Self::Institutions,
        Self::Income,
        Self::FixedExpenses,
        Self::BudgetPlan,
        Self::Goals,
    ];

    pub fn number(self) -> u8 {
        self as u8
    }
}

/// Step 2's answer, each field `None` where the person gave none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    pub display_currency: Option<Currency>,
    pub cryptos: Option<Picks<Crypto>>,
    pub stock_interest: Option<StockInterest>,
}

/// The answer to a step from 2 to 7, `None` where the person gave none. Step 1's, the name and
/// the phone number, is identity's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepAnswer {
    Preferences(Preferences),
    Institutions(Option<Picks<Institution>>),
    Income(Option<Income>),
    FixedExpenses(Option<FixedExpenses>),
    BudgetPlan(Option<PlanChoice>),
    Goals(Option<Goals>),
}

impl StepAnswer {
    pub fn step(&self) -> Step {
        match self {
            Self::Preferences(_) => Step::Preferences,
            Self::Institutions(_) => Step::Institutions,
            Self::Income(_) => Step::Income,
            Self::FixedExpenses(_) => Step::FixedExpenses,
            Self::BudgetPlan(_) => Step::BudgetPlan,
            Self::Goals(_) => Step::Goals,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_are_numbered_1_to_7() {
        assert_eq!(Step::ALL.map(Step::number), [1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn each_answer_is_to_its_step() {
        let preferences = Preferences {
            display_currency: None,
            cryptos: None,
            stock_interest: None,
        };
        let steps = [
            StepAnswer::Preferences(preferences),
            StepAnswer::Institutions(None),
            StepAnswer::Income(None),
            StepAnswer::FixedExpenses(None),
            StepAnswer::BudgetPlan(None),
            StepAnswer::Goals(None),
        ]
        .map(|answer| answer.step());
        assert_eq!(steps, &Step::ALL[1..]);
    }
}
