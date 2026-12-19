//! `OnboardingGoals`: onboarding's seventh step, the person's financial goals.

use barras_settings::domain::goal::Goal;
use barras_settings::domain::picks::{Goals, GoalsError};
use barras_settings::domain::step::StepAnswer;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::codes;
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// The goals a person works towards, 1 to 4 and none twice; `null` or left out when they
/// skipped the step.
#[derive(Deserialize, Serialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnboardingGoals {
    /// Codes of `goals` in `GET /api/v1/options`.
    #[garde(skip)]
    #[schema(min_items = 1, max_items = 4)]
    goals: Option<Vec<String>>,
}

impl OnboardingGoals {
    pub(crate) fn into_answer(self) -> Result<StepAnswer, ApiError> {
        let Some(sent) = self.goals else {
            return Ok(StepAnswer::Goals(None));
        };
        // Too many before the items: the count beats an unknown code and a repeat, as it does in
        // `Goals::new`, and bounds the list before any item is read. An empty list has no item,
        // so `Goals::new` answers its count the same way.
        if sent.len() > Goals::MAX {
            return Err(refused(GoalsError::Count));
        }
        let mut refusals = Refusals::default();
        let goals = refusals.items::<Goal>("goals", &sent);
        let goals = refusals.finish(goals)?;
        let goals = Goals::new(goals).map_err(refused)?;
        Ok(StepAnswer::Goals(Some(goals)))
    }
}

/// The key a rule of the goals names: the list for how many, the later item for a repeat. The
/// body refuses too many itself; `Goals::new` answers an empty list and a repeat.
fn refused(error: GoalsError) -> ApiError {
    let key = match error {
        GoalsError::Count => "goals".to_owned(),
        GoalsError::Repeated { index } => format!("goals[{index}]"),
    };
    let mut refusals = Refusals::default();
    refusals.refuse(key, IS_NOT_VALID);
    refusals.into_error()
}

impl From<Option<Goals>> for OnboardingGoals {
    fn from(goals: Option<Goals>) -> Self {
        Self {
            goals: goals.map(|goals| codes(goals.as_slice())),
        }
    }
}
