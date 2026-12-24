//! The budgets module's persistence: a person's limits, in `barras.budgets`, on the primary pool,
//! since a person lists them right after changing one.
//!
//! Every failure answers `BudgetsError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound.

mod budget_repository;

use std::fmt;

use barras_budgets::domain::errors::BudgetsError;

use crate::DatabaseUnavailable;

pub use budget_repository::BudgetRepository;

/// Why the budgets could not answer: the cause of `BudgetsError::Unavailable`.
#[derive(Debug)]
enum StoreError {
    /// The database could not answer.
    Database(DatabaseUnavailable),
    /// A row holds a value its domain type refuses, or a code outside its catalog.
    Unreadable,
    /// The person was deleted while their token still stood.
    PersonGone,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(cause) => write!(f, "cannot use the budgets table: {cause}"),
            Self::Unreadable => f.write_str("a row of barras.budgets cannot be read"),
            Self::PersonGone => f.write_str("the person of the budget is gone"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for BudgetsError {
    fn from(error: StoreError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> BudgetsError {
    StoreError::Database(DatabaseUnavailable::from(&error)).into()
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_kernel::AppError as _;

    use super::*;

    #[test]
    fn every_failure_is_unavailable_and_names_no_value() {
        let failures = [
            database(sqlx::Error::PoolTimedOut),
            StoreError::Unreadable.into(),
            StoreError::PersonGone.into(),
        ];
        let causes = failures.map(|failure| {
            assert_eq!(failure.code(), BudgetsError::UNAVAILABLE);
            failure.source().unwrap().to_string()
        });
        assert!(causes[0].starts_with("cannot use the budgets table: "));
        assert_eq!(causes[1], "a row of barras.budgets cannot be read");
        assert_eq!(causes[2], "the person of the budget is gone");
    }
}
