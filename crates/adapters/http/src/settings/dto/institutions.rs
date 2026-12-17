//! `OnboardingInstitutions`: onboarding's third step, the institutions a person uses.

use barras_settings::domain::institution::Institution;
use barras_settings::domain::picks::Picks;
use barras_settings::domain::step::StepAnswer;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{Refusals, codes};
use crate::error::ApiError;

/// The banks, wallets and brokers a person uses; an empty list when they use none, `null` or
/// left out when they skipped the step.
#[derive(Deserialize, Serialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnboardingInstitutions {
    /// Codes of `institutions` in `GET /api/v1/options`, none twice.
    #[garde(skip)]
    #[schema(max_items = 15)]
    institutions: Option<Vec<String>>,
}

impl OnboardingInstitutions {
    pub(crate) fn into_answer(self) -> Result<StepAnswer, ApiError> {
        let mut refusals = Refusals::default();
        let institutions = refusals.optional(self.institutions, |refusals, sent| {
            refusals.picks::<Institution>("institutions", sent)
        });
        Ok(StepAnswer::Institutions(refusals.finish(institutions)?))
    }
}

impl From<Option<Picks<Institution>>> for OnboardingInstitutions {
    fn from(institutions: Option<Picks<Institution>>) -> Self {
        Self {
            institutions: institutions.map(|picks| codes(picks.as_slice())),
        }
    }
}
