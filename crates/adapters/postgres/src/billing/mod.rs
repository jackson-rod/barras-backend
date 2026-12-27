//! The billing module's persistence: each customer of RevenueCat and what their last reading said,
//! in `barras.billing_customers` and `barras.subscriptions`; the notices handled, in
//! `barras.subscription_events`; and the ids to delete at RevenueCat, in `barras.billing_removals`,
//! which the purge of an account writes (BAR-54 plan R4, R8, R11). All take the primary pool: a
//! refresh right after a purchase must see Pro (R2).
//!
//! Every failure answers `BillingError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound, among which are the
//! customers' ids.

mod notice_repository;
mod removal_repository;
mod subscription_repository;

use std::fmt;

use barras_billing::domain::customer::CustomerId;
use barras_billing::domain::errors::BillingError;
use uuid::Uuid;

use crate::DatabaseUnavailable;

pub use notice_repository::NoticeRepository;
pub use removal_repository::RemovalRepository;
pub use subscription_repository::SubscriptionRepository;

/// Why a billing table could not answer: the cause of `BillingError::Unavailable`.
#[derive(Debug)]
enum StoreError {
    /// The database could not answer.
    Database(DatabaseUnavailable),
    /// A row holds a value its domain type refuses, or a code outside its catalog, in the table
    /// named.
    Unreadable { table: &'static str },
    /// The person was deleted before the step.
    PersonGone,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(cause) => write!(f, "cannot use the billing tables: {cause}"),
            Self::Unreadable { table } => write!(f, "a row of barras.{table} cannot be read"),
            Self::PersonGone => f.write_str("the person is gone"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for BillingError {
    fn from(error: StoreError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> BillingError {
    StoreError::Database(DatabaseUnavailable::from(&error)).into()
}

fn customer_id(id: Uuid, table: &'static str) -> Result<CustomerId, StoreError> {
    CustomerId::from_uuid(id).map_err(|_| StoreError::Unreadable { table })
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
                "cannot use the billing tables: the pool is closed",
            ),
            (
                StoreError::Unreadable {
                    table: "subscriptions",
                },
                "a row of barras.subscriptions cannot be read",
            ),
            (StoreError::PersonGone, "the person is gone"),
        ];
        for (failure, sentence) in failures {
            assert_eq!(failure.to_string(), sentence);
            assert_eq!(BillingError::from(failure).code(), "BILLING_UNAVAILABLE");
        }
    }

    #[test]
    fn an_id_of_another_version_is_unreadable() {
        let ours = CustomerId::from_random_bytes([7; 16]);

        assert_eq!(customer_id(ours.expose(), "t").unwrap(), ours);
        assert!(matches!(
            customer_id(Uuid::nil(), "t"),
            Err(StoreError::Unreadable { table: "t" })
        ));
    }
}
