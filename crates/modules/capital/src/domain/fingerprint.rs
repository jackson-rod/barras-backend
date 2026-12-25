//! `Fingerprint`: what tells that a source was read before (BAR-43 spec §3.9; BAR-49 plan R3).

use std::fmt;

/// The keyed digest of a person, a kind of source and what the source said: all that stays of a
/// draft once it is closed. An amount, a day and a shop can be guessed, so it is no plain digest;
/// `Debug` hides it all the same.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fingerprint(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_its_bytes_and_debug_hides_them() {
        let fingerprint = Fingerprint::from_bytes([42; 32]);
        assert_eq!(fingerprint.as_bytes(), &[42; 32]);
        assert_eq!(format!("{fingerprint:?}"), "Fingerprint(******)");
    }
}
