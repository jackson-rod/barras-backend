//! `SubscriptionStore`, the customers and what the last reading of each said.

use std::collections::HashMap;

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::customer::{Customer, CustomerId};
use crate::domain::errors::BillingError;
use crate::domain::reading::{NewReading, Reading};

/// Where a page of the job ends, the next one starting after it.
pub type DueCursor = (OffsetDateTime, UserId);

#[async_trait]
pub trait SubscriptionStore: Send + Sync {
    /// The person's last reading, `None` for somebody never read. It is read from the primary, so
    /// that a refresh right after a purchase sees Pro (BAR-54 plan R2).
    async fn reading(&self, user: UserId) -> Result<Option<Reading>, BillingError>;

    /// The last reading of each of `users` that has one, in one query, whatever their number. One that
    /// cannot be read is left out, so that it takes nobody else's plan away.
    async fn readings(&self, users: &[UserId]) -> Result<HashMap<UserId, Reading>, BillingError>;

    async fn customer(&self, user: UserId) -> Result<Option<Customer>, BillingError>;

    /// Gives the person `drawn` as their id unless they have one, and answers the one they have.
    /// Two calls at once answer the same id: the app may have used the first already.
    async fn keep_customer(
        &self,
        user: UserId,
        drawn: CustomerId,
        now: OffsetDateTime,
    ) -> Result<CustomerId, BillingError>;

    /// The customers among `names`, found in one query, whatever their number.
    async fn named(&self, names: &[CustomerId]) -> Result<Vec<Customer>, BillingError>;

    /// One transaction (BAR-54 plan R4), begun once RevenueCat has answered: it locks the
    /// customer's row, reads what is held, and writes what `reading::decide` says of the two,
    /// asked under that lock, or nothing. The new reading takes the place of every subscription of
    /// the person, with its start and its `next_read_at`. A transfer may leave one subscription
    /// under two people for a moment, so its id is unique within a person alone.
    async fn keep(&self, customer: Customer, new: NewReading) -> Result<Kept, BillingError>;

    /// The customers whose `next_read_at` is not after `now`, by that time and the person, after
    /// the cursor.
    async fn due(
        &self,
        now: OffsetDateTime,
        after: Option<DueCursor>,
        limit: u16,
    ) -> Result<Vec<DueCustomer>, BillingError>;

    /// Puts off the reading of one who could not be read until `until`, unless another reading has
    /// settled it since `due` answered them.
    async fn postpone(&self, due: DueCustomer, until: OffsetDateTime) -> Result<(), BillingError>;
}

/// What `keep` did. The reading held before comes from under the lock, so that of two readings at
/// once only the one that changed the plan says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    Replaced {
        before: Option<Reading>,
        after: Reading,
    },
    /// The one held started later, and stays.
    Later(Reading),
    /// `reading::decide` refused the answer: the reading fails.
    Refused,
    /// The person was deleted meanwhile, or a purge holds them and the store of a job passes over
    /// them: they are still due, if they stay.
    Gone,
}

/// A customer the job reads again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DueCustomer {
    pub customer: Customer,
    pub next_read_at: OffsetDateTime,
}
