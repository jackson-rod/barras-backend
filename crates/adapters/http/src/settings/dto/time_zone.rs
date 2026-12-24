//! `SettingsTimeZone`: the body that sets the time zone the person's months are counted in (BAR-43
//! spec §3.5).

use barras_kernel::{TimeZone, UserId};
use barras_settings::application::SetTimeZoneInput;
use barras_settings::domain::errors::SettingsError;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::setting;
use crate::error::ApiError;
use crate::extract::{IS_NOT_ACCEPTED, IS_NOT_VALID};
use crate::refusals::Refusals;

const KEY: &str = "timeZone";

/// The time zone; `null` or left out goes back to `America/Bogota`.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsTimeZone {
    /// The phone's, by its IANA name, as `America/Bogota`.
    #[garde(skip)]
    #[schema(min_length = 1, max_length = 64, pattern = "^[A-Za-z0-9_+/-]+$")]
    time_zone: Option<String>,
}

impl SettingsTimeZone {
    pub(crate) fn into_input(self, user: UserId) -> Result<SetTimeZoneInput, ApiError> {
        let time_zone = setting(self.time_zone, |refusals, name| {
            refusals.read(KEY, TimeZone::parse(name), IS_NOT_VALID)
        })?;
        Ok(SetTimeZoneInput { user, time_zone })
    }

    /// The answer to a failed save. Only the store knows which names exist, so its refusal of one
    /// is a rule the field broke, as any other of the body.
    pub(crate) fn refused(error: SettingsError) -> ApiError {
        match error {
            SettingsError::TimeZoneUnknown => {
                let mut refusals = Refusals::default();
                refusals.refuse(KEY, IS_NOT_ACCEPTED);
                refusals.into_error()
            }
            other => other.into(),
        }
    }
}
