//! `CodeChallenges`, where the email codes wait to be verified.

use async_trait::async_trait;
use time::Duration;

use crate::domain::consent::ConsentVersion;
use crate::domain::digests::{AddressDigest, CodeDigest};
use crate::domain::errors::IdentityError;

/// What one attempt at a code found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attempt {
    /// The right code. The challenge is gone, and this is the consent it was asked with.
    Signed(ConsentVersion),
    /// A wrong code, with the attempts the challenge has left.
    Wrong { attempts_left: u32 },
    /// No live challenge: none was asked, it expired, it was used, or its attempts ran out.
    NoChallenge,
}

/// The challenges, one per address at most, kept by the address's digest. Neither the address
/// nor the code is stored in clear (BAR-14 spec §3.2).
#[async_trait]
pub trait CodeChallenges: Send + Sync {
    /// Stores a challenge for `lifetime`, in place of any the address had.
    async fn store(
        &self,
        address: AddressDigest,
        code: CodeDigest,
        consent: ConsentVersion,
        lifetime: Duration,
    ) -> Result<(), IdentityError>;

    /// Counts one attempt, then compares, in one step, so that concurrent guesses never pass
    /// `max`. An attempt past `max` finds `NoChallenge`; the right code deletes the challenge, so
    /// only one attempt can be `Signed`.
    async fn attempt(
        &self,
        address: AddressDigest,
        code: CodeDigest,
        max: u32,
    ) -> Result<Attempt, IdentityError>;
}
