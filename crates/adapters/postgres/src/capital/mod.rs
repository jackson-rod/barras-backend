//! The capital module's persistence: a person's accounts, in `barras.accounts`, their investments
//! with each one's movements, in `barras.investments` and `barras.investment_movements`, the
//! categories they made, in `barras.categories`, their income and expenses, in
//! `barras.transactions`, what was read and waits for them to confirm it, in
//! `barras.transaction_drafts`, what repeats every month, in `barras.repetitions`, the money they
//! move between their accounts, in `barras.transfers`, and everyone's capital at the end of each
//! day, in `barras.capital_snapshots`, behind the ports the
//! module declares for them. It takes the primary pool: a person lists what they have right after
//! changing it, and a replica's lag would show the old figures; and the locks that hold a person
//! to a limit must be taken where the inserts land (BAR-23 plan S4). Home, which puts all of
//! them together, and the sums of a month, over `barras.transactions`, take the read pool (BAR-26
//! plan S2; BAR-44 plan R8).
//!
//! Every failure answers `CapitalError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound.

mod account_repository;
mod cash_flow_repository;
mod category_repository;
mod dashboard_repository;
mod draft_repository;
mod investment_repository;
mod repetition_repository;
mod snapshot_repository;
mod transaction_repository;
mod transfer_repository;

use std::fmt;

use barras_capital::domain::errors::CapitalError;
use barras_kernel::UserId;
use sqlx::{PgPool, Postgres};

use crate::DatabaseUnavailable;
use crate::claims::{self, ClaimsError};
use crate::person_lock::step_holding;

pub use account_repository::CapitalAccountRepository;
pub use cash_flow_repository::CapitalCashFlowRepository;
pub use category_repository::CapitalCategoryRepository;
pub use dashboard_repository::CapitalDashboardRepository;
pub use draft_repository::CapitalDraftRepository;
pub use investment_repository::CapitalInvestmentRepository;
pub use repetition_repository::CapitalRepetitionRepository;
pub use snapshot_repository::CapitalSnapshotRepository;
pub use transaction_repository::CapitalTransactionRepository;
pub use transfer_repository::CapitalTransferRepository;

/// Why a capital table could not answer: the cause of `CapitalError::Unavailable`.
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
            Self::Database(cause) => write!(f, "cannot use the capital tables: {cause}"),
            Self::Unreadable { table } => write!(f, "a row of barras.{table} cannot be read"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for CapitalError {
    fn from(error: StoreError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

impl From<ClaimsError> for CapitalError {
    fn from(error: ClaimsError) -> Self {
        match error {
            ClaimsError::Refused(refusal) => refusal.into(),
            ClaimsError::Database(cause) => StoreError::Database(cause).into(),
            ClaimsError::Unreadable => {
                let table = claims::TABLE;
                StoreError::Unreadable { table }.into()
            }
        }
    }
}

/// The step of a write that moves a balance, which holds the person before anything else. Whom the
/// purge took meanwhile is no error of its own, since the write then finds neither the account nor the
/// row it names.
async fn holding_person(
    pool: &PgPool,
    user: UserId,
) -> Result<sqlx::Transaction<'static, Postgres>, CapitalError> {
    Ok(step_holding(pool, user).await.map_err(database)?.0)
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> CapitalError {
    StoreError::Database(DatabaseUnavailable::from(&error)).into()
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use barras_kernel::claim::ClaimError;

    use super::*;

    #[test]
    fn every_failure_is_unavailable_and_names_no_value() {
        let failures = [
            (
                StoreError::Database(DatabaseUnavailable::PoolClosed),
                "cannot use the capital tables: the pool is closed",
            ),
            (
                StoreError::Unreadable { table: "accounts" },
                "a row of barras.accounts cannot be read",
            ),
        ];
        for (failure, sentence) in failures {
            assert_eq!(failure.to_string(), sentence);
            let error = CapitalError::from(failure);
            assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(cause.as_deref(), Some(sentence));
        }
    }

    #[test]
    fn a_failure_of_the_claims_answers_as_any_other_of_capital_s() {
        for (failure, code, cause) in [
            (
                ClaimsError::Refused(ClaimError::Taken),
                CapitalError::RECORD_ID_TAKEN,
                None,
            ),
            (
                ClaimsError::Database(DatabaseUnavailable::PoolClosed),
                CapitalError::UNAVAILABLE,
                Some("cannot use the capital tables: the pool is closed"),
            ),
            (
                ClaimsError::Unreadable,
                CapitalError::UNAVAILABLE,
                Some("a row of barras.record_claims cannot be read"),
            ),
        ] {
            let error = CapitalError::from(failure);
            assert_eq!(error.code(), code);
            let source = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(source.as_deref(), cause);
        }
    }

    #[test]
    fn a_statement_that_failed_answers_what_the_database_said() {
        let error = database(sqlx::Error::PoolTimedOut);
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("cannot use the capital tables: no connection within 2 seconds")
        );
    }
}
