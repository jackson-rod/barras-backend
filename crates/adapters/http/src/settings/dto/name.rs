//! `OnboardingName`: the body of onboarding's first step, the name and the phone number.

use barras_kernel::{PersonName, PhoneNumber, UserId};
use barras_settings::application::SaveNameInput;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// The name the app greets the person by, and their phone number, which `null` or leaving it
/// out clears.
// No `Debug`: it holds a person's name and phone number.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnboardingName {
    /// 1 to 50 characters, counted once the white space at both ends is trimmed.
    #[garde(skip)]
    #[schema(min_length = 1, max_length = 50)]
    name: String,
    /// In E.164: `+`, the country code and the number.
    #[garde(skip)]
    #[schema(pattern = r"^\+[1-9][0-9]{6,14}$")]
    phone: Option<String>,
}

impl OnboardingName {
    pub(crate) fn into_input(self, user: UserId) -> Result<SaveNameInput, ApiError> {
        let mut refusals = Refusals::default();
        let name = refusals.read("name", PersonName::parse(&self.name), IS_NOT_VALID);
        let phone = refusals.optional(self.phone, |refusals, phone| {
            refusals.read("phone", PhoneNumber::parse(phone), IS_NOT_VALID)
        });
        let (name, phone) = refusals.finish(name.zip(phone))?;
        Ok(SaveNameInput { user, name, phone })
    }
}
