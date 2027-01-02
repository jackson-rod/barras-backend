//! The settings module's persistence: a person's settings, in `barras.user_settings`, their
//! onboarding, its progress there and its answers in `barras.financial_profiles`, the push
//! token of each session, in `barras.device_tokens`, and the notifications whose receipt is still to
//! be read, in `barras.push_tickets`, behind the ports the module declares for them.
//! Each takes the primary pool: a person reads their settings and answers right after writing them,
//! and a replica's lag would show the old ones (BAR-19 plan S9). The one exception is the targets
//! of a notification, which no write of the person's precedes, on the read pool.
//!
//! Every failure answers `SettingsError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound.

mod device_token_repository;
mod onboarding_repository;
mod push_ticket_repository;
mod settings_repository;

use std::fmt;

use barras_settings::domain::errors::SettingsError;

use crate::DatabaseUnavailable;

pub use device_token_repository::DeviceTokenRepository;
pub use onboarding_repository::OnboardingRepository;
pub use push_ticket_repository::PushTicketRepository;
pub use settings_repository::SettingsRepository;

/// Why a settings table could not answer: the cause of `SettingsError::Unavailable`.
#[derive(Debug)]
enum StoreError {
    /// The database could not answer.
    Database(DatabaseUnavailable),
    /// A row holds a value its domain type refuses, or a code outside its catalog, in the table
    /// named.
    Unreadable { table: &'static str },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(cause) => write!(f, "cannot use the settings tables: {cause}"),
            Self::Unreadable { table } => write!(f, "a row of barras.{table} cannot be read"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for SettingsError {
    fn from(error: StoreError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> SettingsError {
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
                "cannot use the settings tables: the pool is closed",
            ),
            (
                StoreError::Unreadable {
                    table: "user_settings",
                },
                "a row of barras.user_settings cannot be read",
            ),
        ];
        for (failure, sentence) in failures {
            assert_eq!(failure.to_string(), sentence);
            let error = SettingsError::from(failure);
            assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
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
            Some("cannot use the settings tables: no connection within 2 seconds")
        );
    }
}
