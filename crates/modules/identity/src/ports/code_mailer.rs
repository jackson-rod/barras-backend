//! `CodeMailer`, which hands an email code to the queue that sends it.

use crate::domain::code_email::CodeEmail;
use crate::domain::errors::IdentityError;

/// The queue of the email codes. It only queues, so it never waits on the mail server (BAR-15
/// plan, R10).
///
/// A place is held before the code is stored, and the email fills it after: a full queue then
/// answers `SignInUnavailable` before the address's limit counts the request or the new code
/// replaces the one before it (ADR-0039).
pub trait CodeMailer: Send + Sync {
    /// Holds a place in the queue; a full queue answers `SignInUnavailable`.
    fn reserve(&self) -> Result<Box<dyn QueuePlace>, IdentityError>;
}

/// A place held in the queue. Dropped unfilled, it is free again.
pub trait QueuePlace: Send {
    /// Queues the email in the place held, which cannot fail.
    fn fill(self: Box<Self>, email: CodeEmail);
}
