//! The body of `POST /auth/passkeys/sign-in`: the platform's answer to a sign-in's options, as
//! WebAuthn's JSON writes it (BAR-95 plan R5).

use barras_identity::application::SignInWithPasskeyInput;
use barras_identity::domain::ceremony::CeremonyId;
use barras_identity::domain::passkey::SignInAnswer;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::webauthn::{bytes, credential_id, public_key, same_bytes_as, user_id};
use super::{field, parses};
use crate::error::ApiError;

/// A sign-in's ceremony, and the credential that signed its challenge.
// No `Debug`: it names a live ceremony and carries a signature that signs a person in. Members it
// does not list, such as `clientExtensionResults`, are accepted and ignored: platforms add their
// own.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PasskeySignInBody {
    /// The `ceremonyId` that the sign-in's options gave.
    #[garde(custom(parses(CeremonyId::parse)))]
    #[schema(pattern = "^[A-Za-z0-9_-]{43}$")]
    ceremony_id: String,
    #[garde(dive)]
    credential: SignInCredential,
}

/// The W3C's `AuthenticationResponseJSON`: every binary value in base64url without padding.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignInCredential {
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
    response: AssertionResponse,
}

/// The W3C's `AuthenticatorAssertionResponseJSON`. Its `userHandle`, optional there, is required
/// here: sign-in finds the passkey by its credential and checks it against the user it names.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AssertionResponse {
    // Spelled so that camelCase writes WebAuthn's `clientDataJSON`: a field renamed on its own
    // would keep garde's key, and the 422 would name a field nobody sent.
    #[garde(custom(parses(bytes)))]
    #[schema(pattern = "^[A-Za-z0-9_-]+$")]
    client_data_j_s_o_n: String,
    #[garde(custom(parses(bytes)))]
    #[schema(pattern = "^[A-Za-z0-9_-]+$")]
    authenticator_data: String,
    #[garde(custom(parses(bytes)))]
    #[schema(pattern = "^[A-Za-z0-9_-]+$")]
    signature: String,
    /// The 16 bytes of the user's id.
    #[garde(custom(parses(user_id)))]
    #[schema(pattern = "^[A-Za-z0-9_-]{22}$")]
    user_handle: String,
}

impl PasskeySignInBody {
    pub(crate) fn into_input(self) -> Result<SignInWithPasskeyInput, ApiError> {
        let SignInCredential {
            raw_id, response, ..
        } = self.credential;
        Ok(SignInWithPasskeyInput {
            ceremony_id: field("ceremonyId", &self.ceremony_id, CeremonyId::parse)?,
            answer: SignInAnswer {
                credential_id: field("credential.rawId", &raw_id, credential_id)?,
                client_data: field(
                    "credential.response.clientDataJSON",
                    &response.client_data_j_s_o_n,
                    bytes,
                )?,
                authenticator_data: field(
                    "credential.response.authenticatorData",
                    &response.authenticator_data,
                    bytes,
                )?,
                signature: field("credential.response.signature", &response.signature, bytes)?,
                user_handle: field(
                    "credential.response.userHandle",
                    &response.user_handle,
                    user_id,
                )?,
            },
        })
    }
}
