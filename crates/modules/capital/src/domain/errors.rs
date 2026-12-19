//! `CapitalError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;

use barras_kernel::{AppError, ErrorKind};
use thiserror::Error;

/// What lay behind a failure of a store, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the capital module. Its `Display` is the message for developers, which the
/// client receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes
/// what the caller sent, nor the cause of a failure.
#[derive(Debug, Error)]
pub enum CapitalError {
    /// No active account of the person has that id: none, another person's or an archived one.
    #[error("the account was not found")]
    AccountNotFound,
    /// The person holds `ACCOUNT_LIMIT` active accounts already.
    #[error("the person holds the most active accounts allowed")]
    AccountLimitReached,
    /// An archive of an account whose balance is not 0.
    #[error("an account is archived only with a balance of 0")]
    AccountNotEmpty,
    /// An institution given to a cash account, or none to an account of another kind.
    #[error("the institution does not fit the account's kind")]
    InstitutionNotAllowed,
    /// Postgres did not answer.
    #[error("the capital store is unavailable")]
    Unavailable(#[source] Cause),
}

// The codes as constants too, for the routes that list them.
impl CapitalError {
    pub const ACCOUNT_NOT_FOUND: &'static str = "ACCOUNT_NOT_FOUND";
    pub const ACCOUNT_LIMIT_REACHED: &'static str = "ACCOUNT_LIMIT_REACHED";
    pub const ACCOUNT_NOT_EMPTY: &'static str = "ACCOUNT_NOT_EMPTY";
    pub const INSTITUTION_NOT_ALLOWED: &'static str = "INSTITUTION_NOT_ALLOWED";
    pub const UNAVAILABLE: &'static str = "CAPITAL_UNAVAILABLE";
}

impl AppError for CapitalError {
    fn code(&self) -> &'static str {
        match self {
            Self::AccountNotFound => Self::ACCOUNT_NOT_FOUND,
            Self::AccountLimitReached => Self::ACCOUNT_LIMIT_REACHED,
            Self::AccountNotEmpty => Self::ACCOUNT_NOT_EMPTY,
            Self::InstitutionNotAllowed => Self::INSTITUTION_NOT_ALLOWED,
            Self::Unavailable(_) => Self::UNAVAILABLE,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::AccountNotFound => ErrorKind::NotFound,
            Self::AccountLimitReached | Self::AccountNotEmpty => ErrorKind::Conflict,
            Self::InstitutionNotAllowed => ErrorKind::Validation,
            Self::Unavailable(_) => ErrorKind::Unavailable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_error() -> [(CapitalError, &'static str, ErrorKind); 5] {
        [
            (
                CapitalError::AccountNotFound,
                "ACCOUNT_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                CapitalError::AccountLimitReached,
                "ACCOUNT_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::AccountNotEmpty,
                "ACCOUNT_NOT_EMPTY",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::InstitutionNotAllowed,
                "INSTITUTION_NOT_ALLOWED",
                ErrorKind::Validation,
            ),
            (
                CapitalError::Unavailable("postgres did not answer".into()),
                "CAPITAL_UNAVAILABLE",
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
    fn a_failure_keeps_its_cause_as_its_source_and_out_of_its_message() {
        let error = CapitalError::Unavailable("postgres did not answer".into());
        assert!(!error.to_string().contains("did not answer"));
        let source = error.source().map(ToString::to_string);
        assert!(source.is_some_and(|text| text.ends_with("did not answer")));
    }
}
