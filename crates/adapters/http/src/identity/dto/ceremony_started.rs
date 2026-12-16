//! The `data` of `POST /auth/passkeys/registration/options` and `POST
//! /auth/passkeys/sign-in/options` (BAR-95 plan R5).

use barras_identity::domain::passkey;
use serde::Serialize;
use serde_json::{Map, Value};
use utoipa::ToSchema;

use crate::error::ApiError;

/// A passkey's ceremony started: the id its answer names, and the options to hand the platform.
// No `Debug`: it names a live ceremony.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CeremonyStarted {
    /// Sent back with the answer, within 5 minutes.
    #[schema(pattern = "^[A-Za-z0-9_-]{43}$")]
    ceremony_id: String,
    /// The `publicKey` member of WebAuthn's options: the W3C's
    /// `PublicKeyCredentialCreationOptionsJSON` to register a passkey,
    /// `PublicKeyCredentialRequestOptionsJSON` to sign in with one. Every binary value is in
    /// base64url without padding.
    #[schema(value_type = Object)]
    options: Map<String, Value>,
}

impl TryFrom<passkey::CeremonyStarted> for CeremonyStarted {
    type Error = ApiError;

    /// Options that are not a JSON object are a fault of the app, never of the caller: 500. Its
    /// detail is a fixed sentence: serde_json's can quote the value it refused, and the options
    /// hold the challenge and, to register, the user's address.
    fn try_from(started: passkey::CeremonyStarted) -> Result<Self, ApiError> {
        let options = serde_json::from_str(started.options.as_str()).map_err(|_| {
            ApiError::internal("the passkey options are not a JSON object".to_owned())
        })?;
        Ok(Self {
            ceremony_id: started.ceremony_id.as_str().to_owned(),
            options,
        })
    }
}

#[cfg(test)]
mod tests {
    use axum::response::IntoResponse;
    use barras_identity::domain::ceremony::CeremonyId;
    use barras_identity::domain::passkey::PasskeyOptions;
    use serde_json::json;

    use super::*;

    fn started(options: &str) -> passkey::CeremonyStarted {
        passkey::CeremonyStarted {
            ceremony_id: CeremonyId::parse(&"c".repeat(43)).unwrap(),
            options: PasskeyOptions::new(options.to_owned()).unwrap(),
        }
    }

    #[test]
    fn the_options_are_handed_on_as_an_object() {
        let answer = CeremonyStarted::try_from(started(r#"{"challenge":"AQI"}"#)).unwrap();

        assert_eq!(
            serde_json::to_value(answer).unwrap(),
            json!({ "ceremonyId": "c".repeat(43), "options": { "challenge": "AQI" } })
        );
    }

    #[test]
    fn options_that_are_not_a_json_object_answer_500() {
        for options in ["not json", r#"["challenge"]"#] {
            let refused = CeremonyStarted::try_from(started(options)).err().unwrap();

            assert_eq!(refused.into_response().status(), 500, "{options}");
        }
    }
}
