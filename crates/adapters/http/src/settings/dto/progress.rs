//! `OnboardingProgress`: how far a person has gone, which each save of the onboarding answers.

use barras_settings::domain::progress::Progress;
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// The last step a person saved, and when they completed the onboarding.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnboardingProgress {
    /// The last step saved, from 0, none yet, to 7; the app resumes at the next.
    #[schema(minimum = 0, maximum = 7)]
    last_step: u8,
    /// When the person completed the onboarding; `null` until then.
    #[schema(value_type = Option<String>, format = DateTime)]
    completed_at: Option<Timestamp>,
}

impl From<Progress> for OnboardingProgress {
    fn from(progress: Progress) -> Self {
        Self {
            last_step: progress.last_step(),
            completed_at: progress.completed_at().map(Timestamp::from),
        }
    }
}
