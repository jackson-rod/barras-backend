//! `SubscriptionSource`, which reads a customer at RevenueCat.

use std::time::Duration;

use async_trait::async_trait;

use crate::domain::customer::CustomerId;
use crate::domain::errors::BillingError;
use crate::domain::reading::CustomerAnswer;

#[async_trait]
pub trait SubscriptionSource: Send + Sync {
    /// Every subscription of the customer, or that RevenueCat does not know them. An answer that
    /// is not whole is an error, never a shorter list: the list takes the place of all we hold.
    ///
    /// It answers `Unavailable` once `within` has passed, its pages and retries included. The
    /// implementation keeps that time, since a module has no timer; the use case hands out what is
    /// left of the request's (BAR-54 plan R8b). The one given to the hourly job also keeps its
    /// pace, and the wait for its turn counts in `within`. An error never holds the id.
    async fn read(
        &self,
        customer: CustomerId,
        within: Duration,
    ) -> Result<CustomerAnswer, BillingError>;
}
