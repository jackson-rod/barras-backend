//! `NonceStore`, where the nonces handed out wait for the sign-in that spends them.

use async_trait::async_trait;
use time::Duration;

use crate::domain::digests::NonceDigest;
use crate::domain::errors::IdentityError;

/// The nonces of BAR-16 plan R1 and R2, kept by their digests, each for its lifetime and spent
/// once. Down, each method answers `IdentityError::SignInUnavailable`.
#[async_trait]
pub trait NonceStore: Send + Sync {
    /// Keeps a nonce for `lifetime`. A digest held already is refused,
    /// `IdentityError::SignInUnavailable`, and kept as it was: two draws that meet within a
    /// lifetime mean the random source has failed.
    async fn store(&self, nonce: &NonceDigest, lifetime: Duration) -> Result<(), IdentityError>;

    /// Spends a nonce: `true` when it was held and had not expired, after which no other call
    /// finds it, so that two sign-ins racing on one nonce spend it once. A store that runs the
    /// spend but answers too late answers `IdentityError::SignInUnavailable` with the nonce
    /// spent, and the person asks for another.
    async fn consume(&self, nonce: &NonceDigest) -> Result<bool, IdentityError>;
}
