//! `Plans`, what says which plan a person is on: the billing module, through a bridge.

use async_trait::async_trait;
use barras_kernel::{Entitlements, UserId};

use crate::domain::errors::IdentityError;

/// The plan of each person (BAR-54 plan R1), asked wherever a `Me` is made.
#[async_trait]
pub trait Plans: Send + Sync {
    /// The person's plan and its end, as the primary has them, so that a refresh right after a
    /// purchase was read sees Pro. It gives up well before a request's own time runs out: a
    /// refresh cut there has rotated its token, and its answer is lost.
    async fn of(&self, user: UserId) -> Result<Entitlements, IdentityError>;

    /// Told when a sign-in or a refresh went on with Lite since `of` failed (BAR-54 plan R2). It
    /// takes the failure alone, so that the log cannot say whose plan it was, and has no answer:
    /// it fails no session.
    fn report_unread(&self, error: &IdentityError);
}
