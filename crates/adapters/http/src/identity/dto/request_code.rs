//! The body of `POST /auth/email/code`.

use std::net::IpAddr;

use barras_identity::application::RequestEmailCodeInput;
use barras_identity::domain::consent::ConsentVersion;
use barras_identity::domain::email_address::EmailAddress;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{field, parses};
use crate::error::ApiError;

/// An address to send a code to, and the version of the consent the person accepted.
// No `Debug`: it holds a person's address.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RequestEmailCodeBody {
    #[garde(custom(parses(EmailAddress::parse)))]
    #[schema(format = "email")]
    email: String,
    #[garde(custom(parses(ConsentVersion::parse)))]
    #[schema(pattern = "^[a-z0-9.-]{1,32}$")]
    consent_version: String,
}

impl RequestEmailCodeBody {
    pub(crate) fn into_input(self, peer: IpAddr) -> Result<RequestEmailCodeInput, ApiError> {
        Ok(RequestEmailCodeInput {
            email: field("email", &self.email, EmailAddress::parse)?,
            consent: field(
                "consentVersion",
                &self.consent_version,
                ConsentVersion::parse,
            )?,
            peer,
        })
    }
}
