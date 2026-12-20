//! The identity module's persistence: its consents, accounts, sessions, passkeys and deletions,
//! each behind the port the module declares for it. A step that must happen whole, a sign-in's
//! account and session, a refresh token's rotation, a passkey's registration or a deletion's
//! request, is one transaction on the primary pool (ADR-0039).
//!
//! Every failure answers `IdentityError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound.

mod account_repository;
mod consent_repository;
mod deletion_repository;
mod passkey_repository;
mod session_repository;

use std::fmt;

use barras_identity::domain::errors::IdentityError;

use crate::DatabaseUnavailable;

pub use account_repository::AccountRepository;
pub use consent_repository::ConsentRepository;
pub use deletion_repository::DeletionRepository;
pub use passkey_repository::PasskeyRepository;
pub use session_repository::SessionRepository;

/// The kind of every consent the identity module asks for, as `barras.consent_versions` names it.
const DATA_PROCESSING: &str = "data_processing";

/// Why an identity table could not answer: the cause of `IdentityError::Unavailable`.
#[derive(Debug)]
enum StoreError {
    /// The database could not answer.
    Database(DatabaseUnavailable),
    /// No account has the id, or it has accepted no consent.
    NoAccount,
    /// No consent of the version given is published.
    UnknownConsent,
    /// No consent is published.
    NoConsent,
    /// A row holds a value its domain type refuses, in the table named.
    Unreadable { table: &'static str },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(cause) => write!(f, "cannot use the identity tables: {cause}"),
            Self::NoAccount => f.write_str("no account has that id, or it has accepted no consent"),
            Self::UnknownConsent => f.write_str("no consent of that version is published"),
            Self::NoConsent => f.write_str("no consent is published"),
            Self::Unreadable { table } => write!(f, "a row of barras.{table} cannot be read"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for IdentityError {
    fn from(error: StoreError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> IdentityError {
    StoreError::Database(DatabaseUnavailable::from(&error)).into()
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    #[test]
    fn every_failure_is_unavailable_and_names_no_value() {
        let failures = [
            (
                StoreError::Database(DatabaseUnavailable::PoolClosed),
                "cannot use the identity tables: the pool is closed",
            ),
            (
                StoreError::NoAccount,
                "no account has that id, or it has accepted no consent",
            ),
            (
                StoreError::UnknownConsent,
                "no consent of that version is published",
            ),
            (StoreError::NoConsent, "no consent is published"),
            (
                StoreError::Unreadable { table: "users" },
                "a row of barras.users cannot be read",
            ),
        ];
        for (failure, sentence) in failures {
            assert_eq!(failure.to_string(), sentence);
            let error = IdentityError::from(failure);
            assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(cause.as_deref(), Some(sentence));
        }
    }

    #[test]
    fn a_statement_that_failed_answers_what_the_database_said() {
        let error = database(sqlx::Error::PoolTimedOut);
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("cannot use the identity tables: no connection within 2 seconds")
        );
    }
}
