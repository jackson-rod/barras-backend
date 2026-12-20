//! `IdentityError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;
use std::time::Duration;

use barras_kernel::{AppError, ErrorKind};
use thiserror::Error;

/// What lay behind a failure of a store or a service, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the identity module. Its `Display` is the message for developers, which the
/// client receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes
/// what the caller sent, nor the cause of a failure.
#[derive(Debug, Error)]
pub enum IdentityError {
    /// The consent version sent, or the one a code was asked with, is not the current one.
    #[error("the consent version is not the current one")]
    ConsentOutdated,
    /// A wrong email code, with attempts left.
    #[error("the code is not the one sent")]
    CodeInvalid,
    /// No live code for the address: it expired, was used, or ran out of attempts.
    #[error("no live code for the address")]
    CodeExpired,
    /// A refresh token that is unknown, expired, revoked or reused: one answer for the four,
    /// so that it tells no attacker which. Also an access token whose session is no longer a
    /// live one of its user's, for a write that checks it (ADR-0047).
    #[error("the session has ended")]
    SessionEnded,
    /// A session to close that is not a live one of the person's: unknown, ended or another
    /// person's, one answer for the three, so that it tells nobody which ids exist.
    #[error("no live session of the person has this id")]
    SessionNotFound,
    /// An Apple or Google ID token that fails a check, its nonce included: one answer for
    /// every check, so that it tells no attacker which.
    #[error("the ID token is not valid")]
    IdTokenInvalid,
    /// A provider's token that may not link or create a user by its email: none, one identity
    /// cannot read, or one the provider does not vouch for.
    #[error("the provider does not say the email is verified")]
    EmailNotVerified,
    /// A step that asks for a sign-in at most `RECENT_SIGN_IN` old, from a token whose session
    /// started earlier, or that does not say when.
    #[error("a recent sign-in is required")]
    RecentSignInRequired,
    /// A passkey's answer that fails: no live ceremony, one of another kind or user, an unknown
    /// credential, or the verifier's refusal. One answer for every case, so that it tells no
    /// attacker which.
    #[error("the passkey is not valid")]
    PasskeyInvalid,
    /// A credential id that a user holds already, this one or another.
    #[error("the passkey is registered already")]
    PasskeyAlreadyRegistered,
    /// A user who holds `PASSKEY_LIMIT` passkeys already.
    #[error("the user holds as many passkeys as allowed")]
    PasskeyLimitReached,
    /// A passkey the person does not hold: it never existed, was removed already or is another
    /// person's, so that nobody learns which passkeys others hold.
    #[error("the person holds no passkey of this id")]
    PasskeyNotFound,
    /// A limit on the rate refused the request until `retry_after` has passed.
    #[error("too many requests")]
    RateLimited { retry_after: Duration },
    /// Valkey cannot be reached, the email queue is full, or a key set has not loaded.
    #[error("sign-in is unavailable")]
    SignInUnavailable(#[source] Cause),
    /// Postgres cannot be reached.
    #[error("the identity store is unavailable")]
    Unavailable(#[source] Cause),
}

// The codes as constants too, for the routes that list them.
impl IdentityError {
    pub const CONSENT_OUTDATED: &'static str = "CONSENT_OUTDATED";
    pub const CODE_INVALID: &'static str = "CODE_INVALID";
    pub const CODE_EXPIRED: &'static str = "CODE_EXPIRED";
    pub const SESSION_ENDED: &'static str = "SESSION_ENDED";
    pub const SESSION_NOT_FOUND: &'static str = "SESSION_NOT_FOUND";
    pub const ID_TOKEN_INVALID: &'static str = "ID_TOKEN_INVALID";
    pub const EMAIL_NOT_VERIFIED: &'static str = "EMAIL_NOT_VERIFIED";
    pub const RECENT_SIGN_IN_REQUIRED: &'static str = "RECENT_SIGN_IN_REQUIRED";
    pub const PASSKEY_INVALID: &'static str = "PASSKEY_INVALID";
    pub const PASSKEY_ALREADY_REGISTERED: &'static str = "PASSKEY_ALREADY_REGISTERED";
    pub const PASSKEY_LIMIT_REACHED: &'static str = "PASSKEY_LIMIT_REACHED";
    pub const PASSKEY_NOT_FOUND: &'static str = "PASSKEY_NOT_FOUND";
    pub const RATE_LIMITED: &'static str = "RATE_LIMITED";
    pub const SIGN_IN_UNAVAILABLE: &'static str = "SIGN_IN_UNAVAILABLE";
    pub const UNAVAILABLE: &'static str = "IDENTITY_UNAVAILABLE";
}

impl AppError for IdentityError {
    fn code(&self) -> &'static str {
        match self {
            Self::ConsentOutdated => Self::CONSENT_OUTDATED,
            Self::CodeInvalid => Self::CODE_INVALID,
            Self::CodeExpired => Self::CODE_EXPIRED,
            Self::SessionEnded => Self::SESSION_ENDED,
            Self::SessionNotFound => Self::SESSION_NOT_FOUND,
            Self::IdTokenInvalid => Self::ID_TOKEN_INVALID,
            Self::EmailNotVerified => Self::EMAIL_NOT_VERIFIED,
            Self::RecentSignInRequired => Self::RECENT_SIGN_IN_REQUIRED,
            Self::PasskeyInvalid => Self::PASSKEY_INVALID,
            Self::PasskeyAlreadyRegistered => Self::PASSKEY_ALREADY_REGISTERED,
            Self::PasskeyLimitReached => Self::PASSKEY_LIMIT_REACHED,
            Self::PasskeyNotFound => Self::PASSKEY_NOT_FOUND,
            Self::RateLimited { .. } => Self::RATE_LIMITED,
            Self::SignInUnavailable(_) => Self::SIGN_IN_UNAVAILABLE,
            Self::Unavailable(_) => Self::UNAVAILABLE,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::ConsentOutdated | Self::PasskeyAlreadyRegistered | Self::PasskeyLimitReached => {
                ErrorKind::Conflict
            }
            Self::CodeInvalid
            | Self::CodeExpired
            | Self::SessionEnded
            | Self::IdTokenInvalid
            | Self::PasskeyInvalid => ErrorKind::Unauthenticated,
            Self::EmailNotVerified | Self::RecentSignInRequired => ErrorKind::Forbidden,
            Self::SessionNotFound | Self::PasskeyNotFound => ErrorKind::NotFound,
            Self::RateLimited { .. } => ErrorKind::RateLimited,
            Self::SignInUnavailable(_) | Self::Unavailable(_) => ErrorKind::Unavailable,
        }
    }

    fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after } => Some(*retry_after),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_error() -> [(IdentityError, &'static str, ErrorKind); 15] {
        [
            (
                IdentityError::ConsentOutdated,
                "CONSENT_OUTDATED",
                ErrorKind::Conflict,
            ),
            (
                IdentityError::CodeInvalid,
                "CODE_INVALID",
                ErrorKind::Unauthenticated,
            ),
            (
                IdentityError::CodeExpired,
                "CODE_EXPIRED",
                ErrorKind::Unauthenticated,
            ),
            (
                IdentityError::SessionEnded,
                "SESSION_ENDED",
                ErrorKind::Unauthenticated,
            ),
            (
                IdentityError::SessionNotFound,
                "SESSION_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                IdentityError::IdTokenInvalid,
                "ID_TOKEN_INVALID",
                ErrorKind::Unauthenticated,
            ),
            (
                IdentityError::EmailNotVerified,
                "EMAIL_NOT_VERIFIED",
                ErrorKind::Forbidden,
            ),
            (
                IdentityError::RecentSignInRequired,
                "RECENT_SIGN_IN_REQUIRED",
                ErrorKind::Forbidden,
            ),
            (
                IdentityError::PasskeyInvalid,
                "PASSKEY_INVALID",
                ErrorKind::Unauthenticated,
            ),
            (
                IdentityError::PasskeyAlreadyRegistered,
                "PASSKEY_ALREADY_REGISTERED",
                ErrorKind::Conflict,
            ),
            (
                IdentityError::PasskeyLimitReached,
                "PASSKEY_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                IdentityError::PasskeyNotFound,
                "PASSKEY_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                IdentityError::RateLimited {
                    retry_after: Duration::from_secs(7),
                },
                "RATE_LIMITED",
                ErrorKind::RateLimited,
            ),
            (
                IdentityError::SignInUnavailable("valkey did not answer".into()),
                "SIGN_IN_UNAVAILABLE",
                ErrorKind::Unavailable,
            ),
            (
                IdentityError::Unavailable("postgres did not answer".into()),
                "IDENTITY_UNAVAILABLE",
                ErrorKind::Unavailable,
            ),
        ]
    }

    #[test]
    fn each_error_has_its_code_its_kind_and_a_message() {
        for (error, code, kind) in every_error() {
            assert_eq!((error.code(), error.kind()), (code, kind));
            assert!(!error.to_string().is_empty(), "{code} has no message");
        }
    }

    #[test]
    fn only_a_limit_on_the_rate_says_when_to_try_again() {
        for (error, code, _) in every_error() {
            let expected = (code == "RATE_LIMITED").then_some(Duration::from_secs(7));
            assert_eq!(error.retry_after(), expected, "{code}");
        }
    }

    #[test]
    fn a_failure_keeps_its_cause_as_its_source_and_out_of_its_message() {
        for error in [
            IdentityError::SignInUnavailable("valkey did not answer".into()),
            IdentityError::Unavailable("postgres did not answer".into()),
        ] {
            assert!(!error.to_string().contains("did not answer"));
            let source = error.source().map(ToString::to_string);
            assert!(source.is_some_and(|text| text.ends_with("did not answer")));
        }
    }
}
