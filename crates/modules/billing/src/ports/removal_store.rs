//! `RemovalStore`, the customers whose person deleted their account.

use async_trait::async_trait;

use crate::domain::customer::CustomerId;
use crate::domain::errors::BillingError;

/// The random ids still to delete at RevenueCat, with nothing that says whose they were. The purge
/// of an account leaves them, in the transaction that deletes the person (BAR-54 plan R11).
#[async_trait]
pub trait RemovalStore: Send + Sync {
    /// Those after the cursor, by id, so that one that fails is not read twice in one run.
    async fn pending(
        &self,
        after: Option<CustomerId>,
        limit: u16,
    ) -> Result<Vec<CustomerId>, BillingError>;

    /// Forgets one that RevenueCat has deleted; one forgotten already is no error.
    async fn forget(&self, customer: CustomerId) -> Result<(), BillingError>;
}
