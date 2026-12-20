//! The capital module's persistence: a person's accounts, in `barras.accounts`, their investments
//! with each one's movements, in `barras.investments` and `barras.investment_movements`, and
//! everyone's capital at the end of each day, in `barras.capital_snapshots`, behind the ports the
//! module declares for them. It takes the primary pool: a person lists what they have right after
//! changing it, and a replica's lag would show the old figures; and the locks that hold a person
//! to a limit must be taken where the inserts land (BAR-23 plan S4). Home alone, which puts all of
//! them together, takes the read pool (BAR-26 plan S2).
//!
//! Every failure answers `CapitalError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound.

mod account_repository;
mod dashboard_repository;
mod investment_repository;
mod snapshot_repository;

use std::fmt;

use barras_capital::domain::errors::CapitalError;
use barras_kernel::UserId;
use sqlx::PgConnection;

use crate::DatabaseUnavailable;

pub use account_repository::CapitalAccountRepository;
pub use dashboard_repository::CapitalDashboardRepository;
pub use investment_repository::CapitalInvestmentRepository;
pub use snapshot_repository::CapitalSnapshotRepository;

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

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> CapitalError {
    StoreError::Database(DatabaseUnavailable::from(&error)).into()
}

/// Locks `user` under `namespace`, the first key of `pg_advisory_xact_lock(int4, int4)`, until the
/// transaction ends: a create then counts what the person has once no other create of the same
/// kind can add to it.
async fn lock_person(
    connection: &mut PgConnection,
    namespace: i32,
    user: UserId,
) -> Result<(), CapitalError> {
    sqlx::query!(
        "SELECT pg_advisory_xact_lock($1, $2)",
        namespace,
        person_key(user),
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// The second key of a person's lock: the last four bytes of their id, big-endian, which are
/// random in a UUID v7. Two people who share them only wait for each other.
fn person_key(user: UserId) -> i32 {
    let [.., a, b, c, d] = *user.as_uuid().as_bytes();
    i32::from_be_bytes([a, b, c, d])
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use uuid::Uuid;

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
    fn a_statement_that_failed_answers_what_the_database_said() {
        let error = database(sqlx::Error::PoolTimedOut);
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("cannot use the capital tables: no connection within 2 seconds")
        );
    }

    #[test]
    fn the_person_s_key_is_the_last_four_bytes_of_their_id_big_endian() {
        let keys = [
            (0x0190_0000_0000_7000_8000_0000_0000_0001, 1),
            (0x0190_0000_0000_7000_8000_0000_0102_0304, 0x0102_0304),
            (0x0190_0000_0000_7000_8000_0000_ffff_ffff, -1),
            (0x0190_0000_0000_7000_8000_0000_8000_0000, i32::MIN),
            (0x0190_0000_0000_7000_8000_ffff_0000_0000, 0),
        ];
        for (id, key) in keys {
            let user = UserId::from_uuid(Uuid::from_u128(id));
            assert_eq!(person_key(user), key, "{id:x}");
        }
    }
}
