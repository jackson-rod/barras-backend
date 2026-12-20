//! `RetentionDigester`, the digest under which a deleted account's proof of consent is kept.

use crate::domain::digests::RetentionDigest;
use crate::domain::email_address::EmailAddress;

/// The digest of an address under the retention key, a key of its own, so that no digest of the
/// sign-in's ever matches one (BAR-112 plan R3). It cannot fail.
pub trait RetentionDigester: Send + Sync {
    fn address(&self, address: &EmailAddress) -> RetentionDigest;
}
