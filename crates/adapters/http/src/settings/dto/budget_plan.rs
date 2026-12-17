//! `OnboardingBudgetPlan`: onboarding's sixth step, how a person splits their money.

use barras_settings::domain::budget_plan::BudgetPlan;
use barras_settings::domain::fixed_code::FixedCode;
use barras_settings::domain::plan_choice::{PlanChoice, PlanChoiceError, Shares};
use barras_settings::domain::step::StepAnswer;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::Refusals;
use crate::error::ApiError;
use crate::extract::{IS_NOT_VALID, IS_REQUIRED};

/// The plan a person picked. A fixed plan takes no shares, its split is the one `budgetPlans`
/// of `GET /api/v1/options` gives; `custom` takes all three, each a multiple of 5 from 0 to 60,
/// adding up to 100. Every field `null` or left out skips the step.
#[derive(Deserialize, Serialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnboardingBudgetPlan {
    /// A code of `budgetPlans` in `GET /api/v1/options`.
    #[garde(skip)]
    plan: Option<String>,
    /// The percentage for spending; only with `custom`.
    #[garde(skip)]
    #[schema(minimum = 0, maximum = 60, multiple_of = 5)]
    spending: Option<u8>,
    /// The percentage for saving; only with `custom`.
    #[garde(skip)]
    #[schema(minimum = 0, maximum = 60, multiple_of = 5)]
    saving: Option<u8>,
    /// The percentage for investing; only with `custom`.
    #[garde(skip)]
    #[schema(minimum = 0, maximum = 60, multiple_of = 5)]
    investing: Option<u8>,
}

impl OnboardingBudgetPlan {
    pub(crate) fn into_answer(self) -> Result<StepAnswer, ApiError> {
        let Self {
            plan,
            spending,
            saving,
            investing,
        } = self;
        if plan.is_none() && spending.is_none() && saving.is_none() && investing.is_none() {
            return Ok(StepAnswer::BudgetPlan(None));
        }
        let mut refusals = Refusals::default();
        let plan = refusals
            .require("plan", plan)
            .and_then(|code| refusals.code::<BudgetPlan>("plan", &code));
        let plan = refusals.finish(plan)?;
        let choice = PlanChoice::new(plan, spending, saving, investing).map_err(refused)?;
        Ok(StepAnswer::BudgetPlan(Some(choice)))
    }
}

/// The shares a rule of the plan names, each at its own key.
fn refused(error: PlanChoiceError) -> ApiError {
    let (shares, message) = match error {
        PlanChoiceError::SplitWithFixedPlan(sent) => (sent, IS_NOT_VALID),
        PlanChoiceError::ShareMissing(missing) => (missing, IS_REQUIRED),
        PlanChoiceError::NotAStep(off) => (off, IS_NOT_VALID),
        PlanChoiceError::NotWhole => (
            Shares {
                spending: true,
                saving: true,
                investing: true,
            },
            IS_NOT_VALID,
        ),
    };
    let mut refusals = Refusals::default();
    for (key, named) in [
        ("spending", shares.spending),
        ("saving", shares.saving),
        ("investing", shares.investing),
    ] {
        if named {
            refusals.refuse(key, message);
        }
    }
    refusals.into_error()
}

impl From<Option<PlanChoice>> for OnboardingBudgetPlan {
    fn from(choice: Option<PlanChoice>) -> Self {
        // A fixed plan travels without its split, as a save sends it, so that the app can send
        // back what it read.
        let split = choice
            .filter(|choice| choice.plan().split().is_none())
            .map(PlanChoice::split);
        Self {
            plan: choice.map(|choice| choice.plan().code().to_owned()),
            spending: split.map(|split| split.spending),
            saving: split.map(|split| split.saving),
            investing: split.map(|split| split.investing),
        }
    }
}
