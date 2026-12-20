//! A passkey: its credential id, the record the passkey library keeps of it, the answers that
//! register one and sign in with one, and the limit of a user's passkeys (ADR-0038; BAR-95 plan
//! R2, R5, Q1).

use std::fmt;

use barras_kernel::{UserId, define_id};
use thiserror::Error;
use time::OffsetDateTime;

use super::ceremony::CeremonyId;
use super::device_name::DeviceName;
use super::email_address::EmailAddress;
use super::errors::IdentityError;

/// How many passkeys a user may hold (BAR-95 plan Q1).
pub const PASSKEY_LIMIT: usize = 5;

/// The longest credential id, WebAuthn's limit.
const MAX_CREDENTIAL_ID_LENGTH: usize = 1023;

define_id!(
    /// Identifies a passkey.
    PasskeyId
);

/// The id an authenticator gives a credential: 1 to 1,023 bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CredentialId(Vec<u8>);

/// Bytes that are not a credential id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a credential id is 1 to 1023 bytes")]
pub struct NotACredentialId;

impl CredentialId {
    pub fn new(bytes: Vec<u8>) -> Result<Self, NotACredentialId> {
        if (1..=MAX_CREDENTIAL_ID_LENGTH).contains(&bytes.len()) {
            Ok(Self(bytes))
        } else {
            Err(NotACredentialId)
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// What the passkey library keeps of a passkey, its public key and its counter among it, which
/// only the crypto adapter reads: a text that is not empty. `Debug` hides it, so that no log
/// carries one.
#[derive(Clone, PartialEq, Eq)]
pub struct PasskeyRecord(String);

/// An empty text, which no passkey library writes as its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a passkey record is a text that is not empty")]
pub struct NotAPasskeyRecord;

impl PasskeyRecord {
    pub fn new(text: String) -> Result<Self, NotAPasskeyRecord> {
        library_text(text, NotAPasskeyRecord).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A text a passkey library writes, as its record, its options or its state, which is never
/// empty: `empty` when it is.
pub(super) fn library_text<E>(text: String, empty: E) -> Result<String, E> {
    if text.is_empty() {
        Err(empty)
    } else {
        Ok(text)
    }
}

impl fmt::Debug for PasskeyRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasskeyRecord(..)")
    }
}

/// The options of a ceremony, as the app hands them to the platform, which only the crypto
/// adapter writes: a text that is not empty. `Debug` hides it, as it carries the challenge.
#[derive(Clone, PartialEq, Eq)]
pub struct PasskeyOptions(String);

/// An empty text, which no passkey library writes as its options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("passkey options are a text that is not empty")]
pub struct NotPasskeyOptions;

impl PasskeyOptions {
    pub fn new(text: String) -> Result<Self, NotPasskeyOptions> {
        library_text(text, NotPasskeyOptions).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PasskeyOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasskeyOptions(..)")
    }
}

/// A platform's answer to a registration's options, as bytes (BAR-95 plan R5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationAnswer {
    pub credential_id: CredentialId,
    pub client_data: Vec<u8>,
    pub attestation_object: Vec<u8>,
}

/// A platform's answer to a sign-in's options, as bytes; its user handle is the id of the user
/// the passkey was registered for (BAR-95 plan R5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInAnswer {
    pub credential_id: CredentialId,
    pub client_data: Vec<u8>,
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
    pub user_handle: UserId,
}

/// A passkey the verifier accepted, still to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPasskey {
    pub credential_id: CredentialId,
    pub record: PasskeyRecord,
}

/// A passkey as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPasskey {
    pub id: PasskeyId,
    pub user: UserId,
    pub record: PasskeyRecord,
}

/// What a registration answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegisteredPasskey {
    pub id: PasskeyId,
    pub created_at: OffsetDateTime,
}

/// What the store answers to a registration: the passkey it holds now, and its person's address,
/// read in the same step, so that no later read can fail and lose the email about it (BAR-28 plan
/// S3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub passkey: RegisteredPasskey,
    pub email: EmailAddress,
}

/// A passkey as its person's list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldPasskey {
    pub id: PasskeyId,
    /// The device that registered it, when the app named it.
    pub device_name: Option<DeviceName>,
    pub created_at: OffsetDateTime,
    /// `None` until it first signs its person in.
    pub last_used_at: Option<OffsetDateTime>,
}

/// What a registration's options need of the user: the email the platform shows, and the
/// credentials the user holds already, which the options exclude.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationContext {
    pub email: EmailAddress,
    pub credentials: Vec<CredentialId>,
}

/// What a ceremony's start answers: the id its answer names, and the options for the platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CeremonyStarted {
    pub ceremony_id: CeremonyId,
    pub options: PasskeyOptions,
}

/// Whether a user who holds `held` passkeys may register another.
///
/// # Errors
///
/// `IdentityError::PasskeyLimitReached` once `held` is `PASSKEY_LIMIT` or more.
pub fn check_limit(held: usize) -> Result<(), IdentityError> {
    if held < PASSKEY_LIMIT {
        Ok(())
    } else {
        Err(IdentityError::PasskeyLimitReached)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    #[test]
    fn a_credential_id_is_1_to_1023_bytes() {
        for length in [1, 1023] {
            let id = CredentialId::new(vec![7; length]).unwrap();
            assert_eq!(id.as_bytes(), vec![7; length]);
        }
        for length in [0, 1024] {
            assert_eq!(CredentialId::new(vec![7; length]), Err(NotACredentialId));
        }
    }

    #[test]
    fn a_record_and_options_are_any_text_but_the_empty_one() {
        assert_eq!(PasskeyRecord::new("{}".to_owned()).unwrap().as_str(), "{}");
        assert_eq!(PasskeyRecord::new(String::new()), Err(NotAPasskeyRecord));
        assert_eq!(PasskeyOptions::new("{}".to_owned()).unwrap().as_str(), "{}");
        assert_eq!(PasskeyOptions::new(String::new()), Err(NotPasskeyOptions));
    }

    #[test]
    fn debug_hides_the_record_and_the_options() {
        let record = PasskeyRecord::new("public key".to_owned()).unwrap();
        let options = PasskeyOptions::new("challenge".to_owned()).unwrap();
        assert_eq!(
            format!("{record:?} {options:?}"),
            "PasskeyRecord(..) PasskeyOptions(..)"
        );
    }

    #[test]
    fn a_user_may_register_up_to_five_passkeys() {
        assert_eq!(check_limit(0).err().map(|e| e.code()), None);
        assert_eq!(check_limit(4).err().map(|e| e.code()), None);
        for held in [5, 6] {
            assert_eq!(
                check_limit(held).err().map(|e| e.code()),
                Some(IdentityError::PASSKEY_LIMIT_REACHED),
                "{held}"
            );
        }
    }
}
