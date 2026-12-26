//! `CustomerRemover`, which deletes a customer at RevenueCat.

use std::time::Duration;

use async_trait::async_trait;

use crate::domain::customer::CustomerId;
use crate::domain::errors::BillingError;

#[async_trait]
pub trait CustomerRemover: Send + Sync {
    /// Deletes all that RevenueCat holds of the customer, within `within`, its retries included.
    /// One it does not know is gone already, so that is no error (BAR-54 plan R11). An error never
    /// holds the id.
    async fn remove(&self, customer: CustomerId, within: Duration) -> Result<(), BillingError>;
}
