//! The body of `POST /auth/apple` and `POST /auth/google` (BAR-16 plan R9).

use std::net::IpAddr;

use barras_identity::application::SignInWithProviderInput;
use barras_identity::domain::consent::ConsentVersion;
use barras_identity::domain::id_token::IdToken;
use barras_identity::domain::nonce::Nonce;
use barras_identity::domain::provider::Provider;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{field, parses};
use crate::error::ApiError;

/// The ID token the provider gave the app, the nonce its `nonce` claim was made from, and the
/// version of the consent the person accepted.
// No `Debug`: it holds a token that vouches for its person, and a live nonce.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderSignInBody {
    #[garde(custom(parses(IdToken::parse)))]
    #[schema(min_length = 1, max_length = 8192)]
    id_token: String,
    /// As `POST /auth/nonce` answered it; the token's `nonce` claim is its lower-case hex SHA-256.
    #[garde(custom(parses(Nonce::parse)))]
    #[schema(pattern = "^[A-Za-z0-9_-]{43}$")]
    nonce: String,
    #[garde(custom(parses(ConsentVersion::parse)))]
    #[schema(pattern = "^[a-z0-9.-]{1,32}$")]
    consent_version: String,
}

impl ProviderSignInBody {
    pub(crate) fn into_input(
        self,
        provider: Provider,
        peer: IpAddr,
    ) -> Result<SignInWithProviderInput, ApiError> {
        Ok(SignInWithProviderInput {
            provider,
            id_token: field("idToken", &self.id_token, IdToken::parse)?,
            nonce: field("nonce", &self.nonce, Nonce::parse)?,
            consent: field(
                "consentVersion",
                &self.consent_version,
                ConsentVersion::parse,
            )?,
            peer,
        })
    }
}
