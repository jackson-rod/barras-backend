//! The body of `POST /auth/email/verify`.

use std::net::IpAddr;

use barras_identity::application::VerifyEmailCodeInput;
use barras_identity::domain::code::Code;
use barras_identity::domain::device_name::DeviceName;
use barras_identity::domain::email_address::EmailAddress;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{device_name, field, parses};
use crate::error::ApiError;

/// The address a code was sent to, the code, and the name of the device.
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
    /// The phone's model, as the app reads it: 1 to 64 characters, counted once the white space at
    /// both ends is trimmed. `null` or leaving it out gives the session no name.
    #[garde(inner(custom(parses(DeviceName::parse))))]
    #[schema(min_length = 1, max_length = 64)]
    device_name: Option<String>,
}

impl VerifyEmailCodeBody {
    pub(crate) fn into_input(self, peer: IpAddr) -> Result<VerifyEmailCodeInput, ApiError> {
        Ok(VerifyEmailCodeInput {
            email: field("email", &self.email, EmailAddress::parse)?,
            code: field("code", &self.code, Code::parse)?,
            device_name: device_name(self.device_name.as_deref())?,
            peer,
        })
    }
}
