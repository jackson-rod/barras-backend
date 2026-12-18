//! `SettingsTourSeen`: the body that records a tour the person has seen.

use barras_kernel::UserId;
use barras_settings::application::MarkTourSeenInput;
use barras_settings::domain::tour::Tour;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::refusals::Refusals;

/// A tour of the app the person has seen, so that it is not shown again.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsTourSeen {
    /// A code of `tours` in `GET /api/v1/options`.
    #[garde(skip)]
    tour: String,
}

impl SettingsTourSeen {
    pub(crate) fn into_input(self, user: UserId) -> Result<MarkTourSeenInput, ApiError> {
        let mut refusals = Refusals::default();
        let tour = refusals.code::<Tour>("tour", &self.tour);
        let tour = refusals.finish(tour)?;
        Ok(MarkTourSeenInput { user, tour })
    }
}
