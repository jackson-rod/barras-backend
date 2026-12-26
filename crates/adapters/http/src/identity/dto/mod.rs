//! The bodies of the identity routes and of their answers. A request's field is a string that
//! its domain type's own `parse` checks, through a garde rule, so that a body is refused with
//! every field it breaks at once; the handler then reads the field as its type.

mod accept_consent;
mod ceremony_started;
mod consent;
mod consents;
mod deletion;
mod me;
mod nonce;
mod passkey_registered;
mod passkey_sign_in;
mod passkeys;
mod provider_sign_in;
mod refresh_token;
mod register_passkey;
mod request_code;
mod sessions;
mod sessions_ended;
mod signed_in;
mod verify_code;
mod webauthn;

pub(super) use accept_consent::AcceptConsentBody;
pub(super) use ceremony_started::CeremonyStarted;
pub(super) use consent::Consent;
pub(super) use consents::AcceptedConsents;
pub(super) use deletion::{AccountDeletion, DeletionRequest};
pub(super) use me::Me;
pub(crate) use me::Plan;
pub(super) use nonce::IssuedNonce;
pub(super) use passkey_registered::PasskeyRegistered;
pub(super) use passkey_sign_in::PasskeySignInBody;
pub(super) use passkeys::Passkeys;
pub(super) use provider_sign_in::ProviderSignInBody;
pub(super) use refresh_token::RefreshTokenBody;
pub(super) use register_passkey::RegisterPasskeyBody;
pub(super) use request_code::RequestEmailCodeBody;
pub(super) use sessions::Sessions;
pub(super) use sessions_ended::SessionsEnded;
pub(super) use signed_in::SignedIn;
pub(super) use verify_code::VerifyEmailCodeBody;

use barras_identity::domain::device_name::DeviceName;

use crate::error::{ApiError, FieldErrors};
use crate::extract::IS_NOT_VALID;

/// The garde rule that a field holds what `parse` reads. Its message never quotes the field.
fn parses<T, E>(parse: fn(&str) -> Result<T, E>) -> impl FnOnce(&String, &()) -> garde::Result {
    move |value, ()| {
        parse(value)
            .map(drop)
            .map_err(|_| garde::Error::new(IS_NOT_VALID))
    }
}

/// The field `key` of a body as its domain type. Its garde rule ran the same `parse`, so a
/// refusal here answers the same field of `VALIDATION_FAILED`, never a 500.
fn field<T, E>(key: &str, value: &str, parse: fn(&str) -> Result<T, E>) -> Result<T, ApiError> {
    parse(value).map_err(|_| {
        ApiError::validation(FieldErrors::from([(
            key.to_owned(),
            vec![IS_NOT_VALID.to_owned()],
        )]))
    })
}

/// The `deviceName` of a body as its domain type: none when it is `null` or left out.
fn device_name(value: Option<&str>) -> Result<Option<DeviceName>, ApiError> {
    value
        .map(|name| field("deviceName", name, DeviceName::parse))
        .transpose()
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use axum::response::IntoResponse;
    use barras_identity::domain::code::Code;
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_rule_passes_what_parse_reads_and_refuses_the_rest_without_quoting_it() {
        assert!(parses(Code::parse)(&"123456".to_owned(), &()).is_ok());

        let refused = parses(Code::parse)(&"12345x".to_owned(), &()).unwrap_err();

        assert_eq!(refused.message(), IS_NOT_VALID);
    }

    #[tokio::test]
    async fn a_field_parse_refuses_answers_that_field_of_validation_failed() {
        let response = field("code", "12345x", Code::parse)
            .unwrap_err()
            .into_response();

        assert_eq!(response.status(), 422);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let envelope: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            envelope["error"],
            json!({ "code": "VALIDATION_FAILED", "fields": { "code": ["is not valid"] } })
        );
    }

    #[test]
    fn a_field_parse_reads_is_its_type() {
        let code = field("code", "123456", Code::parse).unwrap();

        assert_eq!(code.as_str(), "123456");
    }
}
