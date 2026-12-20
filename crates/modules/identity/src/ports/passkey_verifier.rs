//! `PasskeyVerifier`, which makes a passkey's options and checks the answers to them.

use barras_kernel::UserId;

use crate::domain::ceremony::PasskeyState;
use crate::domain::email_address::EmailAddress;
use crate::domain::errors::IdentityError;
use crate::domain::passkey::{
    CredentialId, NewPasskey, PasskeyOptions, PasskeyRecord, RegistrationAnswer, SignInAnswer,
};

/// What the check of a sign-in's answer found, when nothing else was wrong with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasskeyCheck {
    /// The answer is right, with the passkey's record when the answer changed it.
    Verified(Option<PasskeyRecord>),
    /// The signature is right, but the passkey's counter did not advance: the passkey may have a
    /// copy. A passkey that keeps no counter, always at 0, is never refused so.
    CounterRefused,
}

/// The passkey library, behind its state and its records, which identity keeps and hands back
/// but never reads (ADR-0038). Synchronous: it holds nothing it must wait for. Each method
/// answers `IdentityError::Unavailable` for a state or a record it cannot read or write.
pub trait PasskeyVerifier: Send + Sync {
    /// A registration's options, for `user`, shown as `email`, that exclude the credentials the
    /// user holds already, and the state that its finish checks the answer against.
    fn start_registration(
        &self,
        user: UserId,
        email: &EmailAddress,
        exclude: &[CredentialId],
    ) -> Result<(PasskeyOptions, PasskeyState), IdentityError>;

    /// The passkey an answer to a registration's options registers:
    /// `IdentityError::PasskeyInvalid` when the answer fails any check against `state`.
    fn finish_registration(
        &self,
        answer: &RegistrationAnswer,
        state: &PasskeyState,
    ) -> Result<NewPasskey, IdentityError>;

    /// A sign-in's options, for whichever passkey answers, and the state that its finish checks
    /// the answer against.
    fn start_sign_in(&self) -> Result<(PasskeyOptions, PasskeyState), IdentityError>;

    /// Checks an answer to a sign-in's options against `state` and the passkey's `record`:
    /// `IdentityError::PasskeyInvalid` when any check but the counter's fails.
    fn finish_sign_in(
        &self,
        answer: &SignInAnswer,
        state: &PasskeyState,
        record: &PasskeyRecord,
    ) -> Result<PasskeyCheck, IdentityError>;
}
