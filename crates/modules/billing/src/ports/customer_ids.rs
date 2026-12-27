//! `CustomerIds`, where a customer's random id comes from.

use crate::domain::customer::CustomerId;
use crate::domain::errors::BillingError;

/// The operating system's random source. The id is a credential, so no weaker one will do.
pub trait CustomerIds: Send + Sync {
    /// A new id, or `Unavailable` when the source fails.
    fn draw(&self) -> Result<CustomerId, BillingError>;
}
