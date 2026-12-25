//! `DraftFingerprints`: what a source is known by once nothing of it is kept, on the key of
//! `API_DRAFT_KEY` (BAR-49 plan R3).

use std::fmt;

use barras_capital::domain::draft::DraftSource;
use barras_capital::domain::fingerprint::Fingerprint;
use barras_capital::ports::Fingerprints;
use barras_kernel::UserId;
use barras_kernel::fixed_code::FixedCode;
use ring::hmac;

use crate::keys::{HmacKey, array};

/// The HMAC-SHA-256, under a key of its own, of the person's id, the kind of source and each piece
/// of what it said, each after its length, so that no two sources make one message. Whoever reads
/// the table cannot try an amount and a shop against it without the key. Another key would leave
/// the sources read before unknown: each would make a second draft, and nothing else.
pub struct DraftFingerprints {
    key: hmac::Key,
}

impl DraftFingerprints {
    #[must_use]
    pub fn new(key: HmacKey) -> Self {
        Self { key: key.key }
    }
}

impl fmt::Debug for DraftFingerprints {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DraftFingerprints(******)")
    }
}

impl Fingerprints for DraftFingerprints {
    fn of(&self, user: UserId, source: DraftSource, text: &[String]) -> Fingerprint {
        let mut message = hmac::Context::with_key(&self.key);
        message.update(user.as_uuid().as_bytes());
        for piece in std::iter::once(source.code()).chain(text.iter().map(String::as_str)) {
            message.update(&(piece.len() as u64).to_be_bytes());
            message.update(piece.as_bytes());
        }
        Fingerprint::from_bytes(array(message.sign().as_ref()))
    }
}
