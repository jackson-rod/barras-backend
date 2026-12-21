//! `DeletionStore`, what the routes write and read of an account's deletion (BAR-112 plan S2).

use async_trait::async_trait;
use time::OffsetDateTime;

use crate::domain::consent::ConsentVersion;
use crate::domain::digests::RetentionDigest;
use crate::domain::errors::IdentityError;
use crate::domain::session::{Asker, SessionLifetimes};

/// What the routes and the command write and read of a deletion. The job has ports of its own
/// (BAR-112 plan R4).
#[async_trait]
pub trait DeletionStore: Send + Sync {
    /// One transaction: `live_asker`, the pending deletion read `FOR UPDATE`, `deletion::request`,
    /// the row written, every session of the person live by `lifetimes` at `now` ended with
    /// `account_deletion`, the asker's own included. `SessionEnded` when the person or the session
    /// is gone.
    async fn request(
        &self,
        asker: Asker,
        digest: RetentionDigest,
        due_at: OffsetDateTime,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Requested, IdentityError>;

    /// One transaction: `live_asker`, then the pending deletion deleted. Answers whether one was.
    async fn cancel(
        &self,
        asker: Asker,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<bool, IdentityError>;

    /// The completed deletions under the digest, the oldest first, each with its consents kept.
    async fn retained(&self, digest: &RetentionDigest)
    -> Result<Vec<RetainedProof>, IdentityError>;
}

/// The deletion as the request left it pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requested {
    pub due_at: OffsetDateTime,
    /// Whether the person signs in with Apple, whose page on removing an app the app then shows
    /// (BAR-97 spec §3.12).
    pub apple_linked: bool,
}

/// One account deleted under an address: when, and the consents it had accepted, kept apart from
/// any other account of the address (BAR-112 plan R8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedProof {
    pub deleted_at: OffsetDateTime,
    pub consents: Vec<RetainedConsent>,
}

/// A version of the consent that a deleted account accepted, and when it first did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedConsent {
    pub version: ConsentVersion,
    pub accepted_at: OffsetDateTime,
}
