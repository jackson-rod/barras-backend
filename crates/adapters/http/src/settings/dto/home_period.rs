//! `SettingsHomePeriod`: the body that sets the period over which Home shows the change of the
//! person's capital (BAR-97 spec §3.13).

use barras_kernel::UserId;
use barras_settings::application::SetHomePeriodInput;
use barras_settings::domain::home_period::HomePeriod;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::setting;
use crate::error::ApiError;

/// Home's period; `null` or left out goes back to one day.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsHomePeriod {
    /// A code of `homePeriods` in `GET /api/v1/options`.
    #[garde(skip)]
    home_period: Option<String>,
}

impl SettingsHomePeriod {
    pub(crate) fn into_input(self, user: UserId) -> Result<SetHomePeriodInput, ApiError> {
        let period = setting(self.home_period, |refusals, code| {
            refusals.code::<HomePeriod>("homePeriod", code)
        })?;
        Ok(SetHomePeriodInput { user, period })
    }
}
