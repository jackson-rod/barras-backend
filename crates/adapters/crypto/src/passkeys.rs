//! Passkeys, on webauthn-rs (ADR-0041): the relying party they are bound to, and identity's
//! `PasskeyVerifier`, which writes a ceremony's options and state, verifies the platform's answer,
//! and keeps each passkey as the library's record of it (BAR-95 plan R5, R7, R11).

use std::fmt;

use barras_identity::domain::ceremony::PasskeyState;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::passkey::{
    CredentialId, NewPasskey, PasskeyOptions, PasskeyRecord, RegistrationAnswer, SignInAnswer,
};
use barras_identity::ports::{PasskeyCheck, PasskeyVerifier};
use barras_kernel::UserId;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;
use url::Url;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, Passkey, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Webauthn, WebauthnBuilder, WebauthnError,
};

/// The name a platform shows beside the passkey.
const NAME: &str = "Barras";

// The causes of `IDENTITY_UNAVAILABLE`, a fixed set: serde's own text can quote what it read.
const STATE_UNREADABLE: &str = "the passkey's ceremony could not be read";
const RECORD_UNREADABLE: &str = "the passkey's record could not be read";
const NOT_WRITTEN: &str = "the passkey library's output could not be written";
const ANSWER_NOT_REBUILT: &str = "the platform's answer could not be rebuilt";
// The library refuses to start a ceremony only for an empty name, which no address is.
const NOT_STARTED: &str = "the passkey library could not start a ceremony";

/// The relying party the passkeys are bound to: its id, a domain, and the origins whose answers
/// it accepts, the web's and one per Android app, by the fingerprint of its signing certificate.
/// Its `Debug` names the id alone, as the configuration that holds it is logged.
#[derive(Clone)]
pub struct RelyingParty {
    id: String,
    webauthn: Webauthn,
}

/// What [`RelyingParty::new`] refuses, naming the rule and never the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum RelyingPartyError {
    #[error("the passkey library refused the relying party's id")]
    Id,
    #[error("every origin is a URL on the relying party's domain or one of its subdomains")]
    Origin,
}

impl RelyingParty {
    /// Builds the relying party `id` for the web `origins`, at least one, and the Android apps
    /// whose signing certificates have the SHA-256 `android_apps`.
    pub fn new(
        id: &str,
        origins: &[String],
        android_apps: &[[u8; 32]],
    ) -> Result<Self, RelyingPartyError> {
        let origins = origins
            .iter()
            .map(|origin| web_origin(id, origin))
            .collect::<Result<Vec<_>, _>>()?;
        let android = android_apps
            .iter()
            .map(android_origin)
            .collect::<Result<Vec<_>, _>>()?;
        let (first, others) = origins.split_first().ok_or(RelyingPartyError::Origin)?;
        let mut builder = WebauthnBuilder::new(id, first)
            .map_err(|_| RelyingPartyError::Origin)?
            .rp_name(NAME);
        for origin in others.iter().chain(&android) {
            builder = builder.append_allowed_origin(origin);
        }
        let webauthn = builder.build().map_err(|_| RelyingPartyError::Id)?;
        Ok(Self {
            id: id.to_owned(),
            webauthn,
        })
    }
}

impl fmt::Debug for RelyingParty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RelyingParty")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

// A web origin, checked against the relying party's id. The builder checks the origin it starts
// from, and an origin appended not at all: so each origin starts a builder of its own, to be
// checked.
fn web_origin(id: &str, origin: &str) -> Result<Url, RelyingPartyError> {
    let origin = Url::parse(origin).map_err(|_| RelyingPartyError::Origin)?;
    WebauthnBuilder::new(id, &origin).map_err(|_| RelyingPartyError::Origin)?;
    Ok(origin)
}

// An Android app's origin, as its platform writes it in the client data: the SHA-256 of its
// signing certificate in base64url without padding (BAR-95 plan S3).
fn android_origin(fingerprint: &[u8; 32]) -> Result<Url, RelyingPartyError> {
    let origin = format!(
        "android:apk-key-hash:{}",
        URL_SAFE_NO_PAD.encode(fingerprint)
    );
    Url::parse(&origin).map_err(|_| RelyingPartyError::Origin)
}

/// Identity's `PasskeyVerifier`, for one relying party.
#[derive(Debug, Clone)]
pub struct Passkeys {
    relying_party: RelyingParty,
}

impl Passkeys {
    pub fn new(relying_party: RelyingParty) -> Self {
        Self { relying_party }
    }

    fn webauthn(&self) -> &Webauthn {
        &self.relying_party.webauthn
    }
}

impl PasskeyVerifier for Passkeys {
    fn start_registration(
        &self,
        user: UserId,
        email: &EmailAddress,
        exclude: &[CredentialId],
    ) -> Result<(PasskeyOptions, PasskeyState), IdentityError> {
        let exclude = exclude.iter().map(|id| id.as_bytes().to_vec()).collect();
        let (challenge, state) = self
            .webauthn()
            .start_passkey_registration(
                user.as_uuid(),
                email.as_str(),
                email.as_str(),
                Some(exclude),
            )
            .map_err(|_| unavailable(NOT_STARTED))?;
        let mut options = public_key(&challenge)?;
        // The library asks for a key the platform may keep or not; a passkey signs in with no
        // user named, so it must keep it (BAR-95 plan R5).
        let selection = options
            .get_mut("authenticatorSelection")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| unavailable(NOT_WRITTEN))?;
        selection.insert("residentKey".to_owned(), json!("required"));
        selection.insert("requireResidentKey".to_owned(), json!(true));
        Ok((
            written(&options, PasskeyOptions::new)?,
            written(&state, PasskeyState::new)?,
        ))
    }

    fn finish_registration(
        &self,
        answer: &RegistrationAnswer,
        state: &PasskeyState,
    ) -> Result<NewPasskey, IdentityError> {
        let state: PasskeyRegistration = read(state.as_str(), STATE_UNREADABLE)?;
        let credential: RegisterPublicKeyCredential = rebuilt(json!({
            "id": URL_SAFE_NO_PAD.encode(answer.credential_id.as_bytes()),
            "rawId": URL_SAFE_NO_PAD.encode(answer.credential_id.as_bytes()),
            "type": "public-key",
            "response": {
                "attestationObject": URL_SAFE_NO_PAD.encode(&answer.attestation_object),
                "clientDataJSON": URL_SAFE_NO_PAD.encode(&answer.client_data),
            },
        }))?;
        let passkey = self
            .webauthn()
            .finish_passkey_registration(&credential, &state)
            .map_err(|_| IdentityError::PasskeyInvalid)?;
        // The library takes the credential from the attestation and never compares the answer's
        // id with it; the passkey is stored, and found, under the answer's.
        if passkey.cred_id().as_slice() != answer.credential_id.as_bytes() {
            return Err(IdentityError::PasskeyInvalid);
        }
        Ok(NewPasskey {
            credential_id: answer.credential_id.clone(),
            record: written(&passkey, PasskeyRecord::new)?,
        })
    }

    fn start_sign_in(&self) -> Result<(PasskeyOptions, PasskeyState), IdentityError> {
        let (challenge, state) = self
            .webauthn()
            .start_discoverable_authentication()
            .map_err(|_| unavailable(NOT_STARTED))?;
        // `publicKey` alone: the library's `mediation` is the browser's, and the app's platform
        // decides how to ask (BAR-95 plan R5).
        let options = public_key(&challenge)?;
        Ok((
            written(&options, PasskeyOptions::new)?,
            written(&state, PasskeyState::new)?,
        ))
    }

    fn finish_sign_in(
        &self,
        answer: &SignInAnswer,
        state: &PasskeyState,
        record: &PasskeyRecord,
    ) -> Result<PasskeyCheck, IdentityError> {
        let state: DiscoverableAuthentication = read(state.as_str(), STATE_UNREADABLE)?;
        let mut passkey: Passkey = read(record.as_str(), RECORD_UNREADABLE)?;
        let credential: PublicKeyCredential = rebuilt(json!({
            "id": URL_SAFE_NO_PAD.encode(answer.credential_id.as_bytes()),
            "rawId": URL_SAFE_NO_PAD.encode(answer.credential_id.as_bytes()),
            "type": "public-key",
            "response": {
                "authenticatorData": URL_SAFE_NO_PAD.encode(&answer.authenticator_data),
                "clientDataJSON": URL_SAFE_NO_PAD.encode(&answer.client_data),
                "signature": URL_SAFE_NO_PAD.encode(&answer.signature),
                "userHandle": URL_SAFE_NO_PAD.encode(answer.user_handle.as_uuid().as_bytes()),
            },
        }))?;
        let verified =
            self.webauthn()
                .finish_discoverable_authentication_v2(&credential, state, &passkey);
        let result = match verified {
            Ok(result) => result,
            // The library judges the counter last, once the signature holds, so only the key
            // itself gets here.
            Err(WebauthnError::CredentialPossibleCompromise) => {
                return Ok(PasskeyCheck::CounterRefused);
            }
            Err(_) => return Err(IdentityError::PasskeyInvalid),
        };
        // A record changes when its counter moves or its backup flags do; only then is it written
        // again (BAR-95 plan R2).
        let changed = match passkey.update_credential(&result) {
            Some(true) => Some(written(&passkey, PasskeyRecord::new)?),
            _ => None,
        };
        Ok(PasskeyCheck::Verified(changed))
    }
}

fn unavailable(cause: &'static str) -> IdentityError {
    IdentityError::Unavailable(cause.into())
}

// The options the platform takes: the `publicKey` member of the library's.
fn public_key(challenge: &impl Serialize) -> Result<Value, IdentityError> {
    serde_json::to_value(challenge)
        .ok()
        .and_then(|mut options| options.get_mut("publicKey").map(Value::take))
        .ok_or_else(|| unavailable(NOT_WRITTEN))
}

// The library's JSON of a value, in the domain's type for it.
fn written<T, E>(
    value: &impl Serialize,
    wrap: impl FnOnce(String) -> Result<T, E>,
) -> Result<T, IdentityError> {
    serde_json::to_string(value)
        .ok()
        .and_then(|text| wrap(text).ok())
        .ok_or_else(|| unavailable(NOT_WRITTEN))
}

fn read<T: DeserializeOwned>(text: &str, cause: &'static str) -> Result<T, IdentityError> {
    serde_json::from_str(text).map_err(|_| unavailable(cause))
}

// An answer as the library reads it: the platform's JSON, its bytes in base64url.
fn rebuilt<T: DeserializeOwned>(credential: Value) -> Result<T, IdentityError> {
    serde_json::from_value(credential).map_err(|_| unavailable(ANSWER_NOT_REBUILT))
}
