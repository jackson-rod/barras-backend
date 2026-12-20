//! `IdentityMailer`, which hands identity's emails to the queue that sends them.

use crate::domain::errors::IdentityError;
use crate::domain::identity_email::IdentityEmail;

/// The queue of identity's emails. It only queues, so it never waits on the mail server (BAR-15
/// plan, R10).
///
/// A place is held before the use case spends or stores anything, and the email fills it after:
/// a full queue then answers `SignInUnavailable` and leaves everything as it was. So a code
/// request counts against no limit and the code before it stays good (ADR-0039).
pub trait IdentityMailer: Send + Sync {
    /// Holds a place in the queue; a full queue answers `SignInUnavailable`.
    fn reserve(&self) -> Result<Box<dyn QueuePlace>, IdentityError>;
}

/// A place held in the queue. Dropped unfilled, it is free again.
pub trait QueuePlace: Send {
    /// Queues the email in the place held, which cannot fail.
    fn fill(self: Box<Self>, email: IdentityEmail);
}
