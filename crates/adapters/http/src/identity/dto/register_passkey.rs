//! The body of `POST /auth/passkeys/registration`: the platform's answer to a registration's
//! options, as WebAuthn's JSON writes it (BAR-95 plan R5).

use barras_identity::application::RegisterPasskeyInput;
use barras_identity::domain::ceremony::CeremonyId;
use barras_identity::domain::device_name::DeviceName;
use barras_identity::domain::passkey::RegistrationAnswer;
use barras_identity::domain::session::Asker;
use garde::Validate;
use serde::Deserialize;
use time::OffsetDateTime;
use utoipa::ToSchema;

use super::webauthn::{bytes, credential_id, public_key, same_bytes_as};
use super::{device_name, field, parses};
use crate::error::ApiError;

/// A registration's ceremony, the credential the platform made for it, and the name of the device.
// No `Debug`: it names a live ceremony. Members it does not list, such as
// `clientExtensionResults`, are accepted and ignored: platforms add their own.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RegisterPasskeyBody {
    /// The `ceremonyId` that the registration's options gave.
    #[garde(custom(parses(CeremonyId::parse)))]
    #[schema(pattern = "^[A-Za-z0-9_-]{43}$")]
    ceremony_id: String,
    #[garde(dive)]
    credential: RegistrationCredential,
    /// The phone's model, as the app reads it: 1 to 64 characters, counted once the white space at
    /// both ends is trimmed. `null` or leaving it out gives the passkey no name.
    #[garde(inner(custom(parses(DeviceName::parse))))]
    #[schema(min_length = 1, max_length = 64)]
    device_name: Option<String>,
}

/// The W3C's `RegistrationResponseJSON`: every binary value in base64url without padding.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RegistrationCredential {
    /// The same bytes as `rawId`.
    #[garde(custom(same_bytes_as(&self.raw_id)))]
    #[schema(pattern = "^[A-Za-z0-9_-]+$")]
    id: String,
    /// The credential's id, 1 to 1023 bytes.
    #[garde(custom(parses(credential_id)))]
    #[schema(pattern = "^[A-Za-z0-9_-]+$")]
    raw_id: String,
    #[garde(custom(parses(public_key)))]
    #[schema(pattern = "^public-key$")]
    r#type: String,
    #[garde(dive)]
    response: AttestationResponse,
}

/// The W3C's `AuthenticatorAttestationResponseJSON`, of which the server reads two members, each
/// not empty.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AttestationResponse {
    // Spelled so that camelCase writes WebAuthn's `clientDataJSON`: a field renamed on its own
    // would keep garde's key, and the 422 would name a field nobody sent.
    #[garde(custom(parses(bytes)))]
    #[schema(pattern = "^[A-Za-z0-9_-]+$")]
    client_data_j_s_o_n: String,
    #[garde(custom(parses(bytes)))]
    #[schema(pattern = "^[A-Za-z0-9_-]+$")]
    attestation_object: String,
}

impl RegisterPasskeyBody {
    /// The use case's input for `asker`, whose session started at `signed_in_at`.
    pub(crate) fn into_input(
        self,
        asker: Asker,
        signed_in_at: Option<OffsetDateTime>,
    ) -> Result<RegisterPasskeyInput, ApiError> {
        let RegistrationCredential {
            raw_id, response, ..
        } = self.credential;
        Ok(RegisterPasskeyInput {
            asker,
            signed_in_at,
            ceremony_id: field("ceremonyId", &self.ceremony_id, CeremonyId::parse)?,
            answer: RegistrationAnswer {
                credential_id: field("credential.rawId", &raw_id, credential_id)?,
                client_data: field(
                    "credential.response.clientDataJSON",
                    &response.client_data_j_s_o_n,
                    bytes,
                )?,
                attestation_object: field(
                    "credential.response.attestationObject",
                    &response.attestation_object,
                    bytes,
                )?,
            },
            device_name: device_name(self.device_name.as_deref())?,
        })
    }
}
