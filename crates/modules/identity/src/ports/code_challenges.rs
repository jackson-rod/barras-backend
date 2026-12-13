//! `CodeChallenges`, where the email codes wait to be verified.

use async_trait::async_trait;
use time::Duration;

use crate::domain::code::Guesses;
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
    /// A live challenge, left untouched: the address made its wrong guesses of the window, and
    /// the next window starts after `retry_after`.
    Locked { retry_after: std::time::Duration },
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
    /// `guesses.per_code`. An attempt past it finds `NoChallenge`; the right code deletes the
    /// challenge, so only one attempt can be `Signed`. The same step counts a wrong guess in the
    /// address's window, and once the window holds `guesses.wrong_per_window` it answers
    /// `Locked`, counting and comparing nothing. With no live challenge, nothing is counted.
    async fn attempt(
        &self,
        address: AddressDigest,
        code: CodeDigest,
        guesses: Guesses,
    ) -> Result<Attempt, IdentityError>;
}
