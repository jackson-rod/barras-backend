//! `CustomerRemover`, which deletes a customer at RevenueCat.

use std::time::Duration;

use async_trait::async_trait;

use crate::domain::customer::CustomerId;
use crate::domain::errors::BillingError;

#[async_trait]
pub trait CustomerRemover: Send + Sync {
    /// Asks RevenueCat to delete all that it holds of the customer, within `within`, its retries
    /// included. It takes the deletion and does it later, so only one it no longer knows is gone
    /// (BAR-54 plan R11). An error never holds the id.
    async fn remove(&self, customer: CustomerId, within: Duration)
    -> Result<Removal, BillingError>;
}

/// What RevenueCat said of a customer to delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// It will delete them.
    Asked,
    /// It does not know them.
    Gone,
}
