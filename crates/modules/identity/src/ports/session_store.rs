//! `SessionStore`, where sessions and their refresh tokens live.

use async_trait::async_trait;
use barras_kernel::{SessionId, UserId};
use time::OffsetDateTime;

use crate::domain::account::Account;
use crate::domain::digests::TokenHash;
use crate::domain::errors::IdentityError;
use crate::domain::session::{Asker, LiveSession, SessionLifetimes};

/// A rotation that went through: the session it kept alive, when it started, and its account as
/// it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rotated {
    pub session: SessionId,
    /// The session's start, its sign-in, which no rotation moves.
    pub created_at: OffsetDateTime,
    pub account: Account,
}

/// What became of a presented refresh token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refreshed {
    Rotated(Rotated),
    /// An unknown token, or one whose session had ended already.
    Refused,
    /// A token replaced before, whose session this very presentation ended. So two presentations
    /// of one token tell of one reuse.
    Reused(SessionId),
}

/// The sessions, each with its chain of refresh tokens, kept by their hashes alone.
#[async_trait]
pub trait SessionStore: Send + Sync {
    /// In one step (BAR-15 plan, R14, R26): reads the presented token and its session, asks
    /// `rotation::decide`, applies its answer, and reads the session's account, so that nothing
    /// that can fail on storage follows the spend. A reuse revokes the session and still commits.
    async fn rotate(
        &self,
        presented: TokenHash,
        replacement: TokenHash,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Refreshed, IdentityError>;

    /// Revokes the session of `token`, as a sign-out. An unknown token changes nothing.
    async fn end(&self, token: TokenHash, now: OffsetDateTime) -> Result<(), IdentityError>;

    /// The sessions of `user` live at `now`, the last used first, then by id: at most
    /// `LISTED_SESSIONS` of them.
    async fn live(
        &self,
        user: UserId,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Vec<LiveSession>, IdentityError>;

    /// Closes `session`, the asker's own included, in one step that first checks the asker
    /// (ADR-0047): `SessionEnded` when their session is not a live one of theirs, whatever the
    /// target, then `SessionNotFound` when the target is not.
    async fn close(
        &self,
        asker: Asker,
        session: SessionId,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<(), IdentityError>;

    /// Closes every live session of the asker's but the one that asks, past the list's limit too,
    /// and answers how many. It checks the asker first, as `close` does.
    async fn close_others(
        &self,
        asker: Asker,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<u64, IdentityError>;
}
