//! The indicators module's persistence: the rates of the currencies, in `barras.fx_rates`, behind
//! the port the module declares for them. The jobs write them and read a day's on the primary
//! pool: `fx_pairs` reads what `fx_trm` may have written a minute before, which a replica's lag
//! could hide. The rates in force, which no write precedes, are read on the read pool (BAR-21
//! plan S7). So are the official figures, in `barras.indicator_observations`, and the rates of the
//! banks, in `barras.bank_rates`, which their jobs write on the primary (BAR-39 plan, task 2).
//!
//! Every failure answers `IndicatorsError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound.

mod bank_rate_repository;
mod observation_repository;
mod rate_repository;

use std::fmt;

use barras_indicators::domain::errors::IndicatorsError;

use crate::DatabaseUnavailable;

pub use bank_rate_repository::BankRateRepository;
pub use observation_repository::ObservationRepository;
pub use rate_repository::RateRepository;

/// Why an indicators table could not answer: the cause of `IndicatorsError::Unavailable`.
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
            Self::Database(cause) => write!(f, "cannot use the indicators tables: {cause}"),
            Self::Unreadable { table } => write!(f, "a row of barras.{table} cannot be read"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for IndicatorsError {
    fn from(error: StoreError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> IndicatorsError {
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
                "cannot use the indicators tables: the pool is closed",
            ),
            (
                StoreError::Unreadable { table: "fx_rates" },
                "a row of barras.fx_rates cannot be read",
            ),
        ];
        for (failure, sentence) in failures {
            assert_eq!(failure.to_string(), sentence);
            let error = IndicatorsError::from(failure);
            assert_eq!(error.code(), "INDICATORS_UNAVAILABLE");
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
            Some("cannot use the indicators tables: no connection within 2 seconds")
        );
    }
}
