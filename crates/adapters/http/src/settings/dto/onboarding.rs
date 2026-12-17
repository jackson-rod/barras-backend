//! `Onboarding`: everything a person has answered in the onboarding, and how far they went.

use barras_settings::domain::onboarding;
use serde::Serialize;
use utoipa::ToSchema;

use super::{
    OnboardingBudgetPlan, OnboardingFixedExpenses, OnboardingGoals, OnboardingIncome,
    OnboardingInstitutions, OnboardingPreferences, OnboardingProgress,
};

/// The onboarding as saved: each step's part in the shape of its body, every field `null` that
/// the person skipped or has not reached, so that the app resumes at the step after
/// `progress.lastStep` and can send back what it read. The name and the phone number are not
/// here: the account holds them.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Onboarding {
    progress: OnboardingProgress,
    preferences: OnboardingPreferences,
    institutions: OnboardingInstitutions,
    income: OnboardingIncome,
    fixed_expenses: OnboardingFixedExpenses,
    budget_plan: OnboardingBudgetPlan,
    goals: OnboardingGoals,
}

impl From<onboarding::Onboarding> for Onboarding {
    fn from(onboarding: onboarding::Onboarding) -> Self {
        Self {
            progress: onboarding.progress.into(),
            preferences: onboarding.preferences.into(),
            institutions: onboarding.institutions.into(),
            income: onboarding.income.into(),
            fixed_expenses: onboarding.fixed_expenses.into(),
            budget_plan: onboarding.budget_plan.into(),
            goals: onboarding.goals.into(),
        }
    }
}
