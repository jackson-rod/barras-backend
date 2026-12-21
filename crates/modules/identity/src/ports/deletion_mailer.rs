//! `DeletionMailer`, which sends the job's emails (BAR-112 plan S3).

use async_trait::async_trait;

use crate::domain::errors::IdentityError;
use crate::domain::identity_email::IdentityEmail;

/// Sends an email and waits for the mail server's answer. A failure is logged by the binary, by
/// its code, and answers `Unavailable`.
#[async_trait]
pub trait DeletionMailer: Send + Sync {
    async fn send(&self, email: IdentityEmail) -> Result<(), IdentityError>;
}
