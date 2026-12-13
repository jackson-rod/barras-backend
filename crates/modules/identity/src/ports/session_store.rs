//! `SessionStore`, where sessions and their refresh tokens live.

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::digests::TokenHash;
use crate::domain::errors::IdentityError;
use crate::domain::session::{SessionId, SessionLifetimes};

/// A rotation that went through: the session it kept alive, and its user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rotated {
    pub session: SessionId,
    pub user: UserId,
}

/// The sessions, each with its chain of refresh tokens, kept by their hashes alone.
#[async_trait]
pub trait SessionStore: Send + Sync {
    /// In one step (BAR-15 plan, R14): reads the presented token and its session, asks
    /// `rotation::decide`, and applies its answer. `None` for every end: an unknown token, a
    /// session that has ended, and a reuse, which revokes the session and still commits.
    async fn rotate(
        &self,
        presented: TokenHash,
        replacement: TokenHash,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Option<Rotated>, IdentityError>;

    /// Revokes the session of `token`, as a sign-out. An unknown token changes nothing.
    async fn end(&self, token: TokenHash, now: OffsetDateTime) -> Result<(), IdentityError>;
}
