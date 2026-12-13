//! `CodeMailer`, which hands an email code to the queue that sends it.

use crate::domain::code_email::CodeEmail;
use crate::domain::errors::IdentityError;

/// The queue of the email codes. It only queues, so it never waits on the mail server; a full
/// queue answers `SignInUnavailable` (BAR-15 plan, R10).
pub trait CodeMailer: Send + Sync {
    /// Queues the email.
    fn enqueue(&self, email: CodeEmail) -> Result<(), IdentityError>;
}
