//! `CashFlowStore`, which adds up a person's income and expenses over some days (BAR-43 spec §3.5;
//! BAR-44 plan R8).

use async_trait::async_trait;
use barras_kernel::{TimeZone, UserId};
use time::{Date, OffsetDateTime};

use crate::domain::cash_flow::{CategorySum, DaysInZone};
use crate::domain::errors::CapitalError;

/// The sums of a person's transactions, and the calendar of the time zones, which the database
/// alone holds. Every failure of the store is `Unavailable`.
#[async_trait]
pub trait CashFlowStore: Send + Sync {
    /// The day it is in `zone` at `at`.
    async fn day_in(&self, zone: &TimeZone, at: OffsetDateTime) -> Result<Date, CapitalError>;

    /// What `user` earned and spent over `days`, those of archived accounts included: one sum per
    /// category, currency and Bogotá day, in an order that is always the same.
    async fn sums(&self, user: UserId, days: &DaysInZone)
    -> Result<Vec<CategorySum>, CapitalError>;
}
