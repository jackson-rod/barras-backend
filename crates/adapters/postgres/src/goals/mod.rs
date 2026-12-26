//! The goals module's persistence: what a person saves for, in `barras.goals`, and the money they set
//! aside for it, in `barras.goal_contributions`, on the primary pool, since a person reads their goals
//! right after a write.
//!
//! Every failure answers `GoalsError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound.

mod contribution_row;
mod goal_repository;
mod goal_row;
mod sums;

use std::fmt;

use barras_goals::domain::errors::GoalsError;

use crate::DatabaseUnavailable;
use crate::claims::{self, ClaimsError};

pub use goal_repository::GoalRepository;

/// The tables of the module, as their unreadable rows name them.
const GOALS: &str = "goals";
const CONTRIBUTIONS: &str = "goal_contributions";

/// Why the goals could not answer: the cause of `GoalsError::Unavailable`.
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
            Self::Database(cause) => write!(f, "cannot use the goals tables: {cause}"),
            Self::Unreadable { table } => write!(f, "a row of barras.{table} cannot be read"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for GoalsError {
    fn from(error: StoreError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

impl From<ClaimsError> for GoalsError {
    fn from(error: ClaimsError) -> Self {
        match error {
            ClaimsError::Refused(refusal) => refusal.into(),
            ClaimsError::Database(cause) => StoreError::Database(cause).into(),
            ClaimsError::Unreadable => unreadable(claims::TABLE),
        }
    }
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> GoalsError {
    StoreError::Database(DatabaseUnavailable::from(&error)).into()
}

/// The answer to a row of `table` that its domain type refuses.
fn unreadable(table: &'static str) -> GoalsError {
    StoreError::Unreadable { table }.into()
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_kernel::AppError as _;
    use barras_kernel::claim::ClaimError;

    use super::*;

    #[test]
    fn every_failure_is_unavailable_and_names_no_value() {
        let closed = || DatabaseUnavailable::PoolClosed;
        for (error, cause) in [
            (
                database(sqlx::Error::PoolTimedOut),
                "cannot use the goals tables: no connection within 2 seconds",
            ),
            (
                ClaimsError::Database(closed()).into(),
                "cannot use the goals tables: the pool is closed",
            ),
            (unreadable(GOALS), "a row of barras.goals cannot be read"),
            (
                ClaimsError::Unreadable.into(),
                "a row of barras.record_claims cannot be read",
            ),
        ] {
            assert_eq!(error.code(), GoalsError::UNAVAILABLE);
            assert_eq!(error.source().unwrap().to_string(), cause);
        }
    }

    #[test]
    fn an_id_refused_keeps_its_own_code() {
        let error = GoalsError::from(ClaimsError::Refused(ClaimError::Taken));
        assert_eq!(error.code(), GoalsError::RECORD_ID_TAKEN);
    }
}
