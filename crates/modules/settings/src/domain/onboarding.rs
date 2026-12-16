//! `Onboarding`: a person's progress and their answers to steps 2 to 7, as the onboarding screen
//! reads them (BAR-96 spec §3.4, §3.5; BAR-19 plan S7).

use super::fixed_expenses::FixedExpenses;
use super::income::Income;
use super::institution::Institution;
use super::picks::{Goals, Picks};
use super::plan_choice::PlanChoice;
use super::progress::Progress;
use super::step::Preferences;

/// A person's onboarding: each answer `None` where the person gave none. Step 2's display
/// currency is the setting as stored, `None` included, never the currency in force.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Onboarding {
    pub progress: Progress,
    pub preferences: Preferences,
    pub institutions: Option<Picks<Institution>>,
    pub income: Option<Income>,
    pub fixed_expenses: Option<FixedExpenses>,
    pub budget_plan: Option<PlanChoice>,
    pub goals: Option<Goals>,
}

impl Onboarding {
    /// The onboarding of a person who has saved nothing, which a read with no row answers.
    pub fn new_person() -> Self {
        Self {
            progress: Progress::not_started(),
            preferences: Preferences {
                display_currency: None,
                cryptos: None,
                stock_interest: None,
            },
            institutions: None,
            income: None,
            fixed_expenses: None,
            budget_plan: None,
            goals: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_person_has_no_answer_and_has_not_started() {
        let onboarding = Onboarding::new_person();

        assert_eq!(onboarding.progress, Progress::not_started());
        assert_eq!(onboarding.preferences.display_currency, None);
        assert_eq!(onboarding.preferences.cryptos, None);
        assert_eq!(onboarding.preferences.stock_interest, None);
        assert_eq!(onboarding.institutions, None);
        assert_eq!(onboarding.income, None);
        assert_eq!(onboarding.fixed_expenses, None);
        assert_eq!(onboarding.budget_plan, None);
        assert_eq!(onboarding.goals, None);
    }
}
