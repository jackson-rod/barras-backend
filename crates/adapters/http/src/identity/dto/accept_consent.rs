//! The body of `POST /me/consent`.

use barras_identity::application::AcceptConsentInput;
use barras_identity::domain::consent::ConsentVersion;
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{field, parses};
use crate::error::ApiError;

/// The version of the consent the user accepts: the current one.
#[derive(Debug, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AcceptConsentBody {
    #[garde(custom(parses(ConsentVersion::parse)))]
    #[schema(pattern = "^[a-z0-9.-]{1,32}$")]
    consent_version: String,
}

impl AcceptConsentBody {
    pub(crate) fn into_input(self, user: UserId) -> Result<AcceptConsentInput, ApiError> {
        Ok(AcceptConsentInput {
            user,
            consent: field(
                "consentVersion",
                &self.consent_version,
                ConsentVersion::parse,
            )?,
        })
    }
}
