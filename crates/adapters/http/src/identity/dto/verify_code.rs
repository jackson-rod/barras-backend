//! The body of `POST /auth/email/verify`.

use std::net::IpAddr;

use barras_identity::application::VerifyEmailCodeInput;
use barras_identity::domain::code::Code;
use barras_identity::domain::email_address::EmailAddress;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{field, parses};
use crate::error::ApiError;

/// The address a code was sent to, and the code.
// No `Debug`: it holds a person's address and a code that signs them in.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VerifyEmailCodeBody {
    #[garde(custom(parses(EmailAddress::parse)))]
    #[schema(format = "email")]
    email: String,
    #[garde(custom(parses(Code::parse)))]
    #[schema(pattern = "^[0-9]{6}$")]
    code: String,
}

impl VerifyEmailCodeBody {
    pub(crate) fn into_input(self, peer: IpAddr) -> Result<VerifyEmailCodeInput, ApiError> {
        Ok(VerifyEmailCodeInput {
            email: field("email", &self.email, EmailAddress::parse)?,
            code: field("code", &self.code, Code::parse)?,
            peer,
        })
    }
}
