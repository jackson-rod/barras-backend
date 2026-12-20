//! `RetentionDigests`: the digest under which a deleted account's proof of consent is kept, on
//! the key of `API_RETENTION_KEY` (BAR-112 plan R3, S9).

use std::fmt;

use barras_identity::domain::digests::RetentionDigest;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::ports::RetentionDigester;
use ring::hmac;

use crate::keys::HmacKey;
use crate::secrets::address_mac;

/// Digests an address under the retention key: the HMAC-SHA-256 of the same message as the
/// sign-in's digest of the address, so that only the two keys keep the two digests apart. The key
/// never changes: a new one would leave every digest kept unable to find its proof (S9).
pub struct RetentionDigests {
    key: hmac::Key,
}

impl RetentionDigests {
    #[must_use]
    pub fn new(key: HmacKey) -> Self {
        Self { key: key.key }
    }
}

impl fmt::Debug for RetentionDigests {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // It holds the key, with which an address finds whether its person was here.
        f.write_str("RetentionDigests(******)")
    }
}

impl RetentionDigester for RetentionDigests {
    fn address(&self, address: &EmailAddress) -> RetentionDigest {
        RetentionDigest::from_bytes(address_mac(&self.key, address))
    }
}
