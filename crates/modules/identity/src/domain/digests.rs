//! The digests that stand for a secret or an address in storage (BAR-14 spec §3.2, §3.5): 32
//! opaque bytes each, one type per use, so that one is never passed for another.

use std::fmt;

/// Defines a digest: a newtype over 32 bytes. Its `Debug` is each digest's own choice, passed
/// in its attributes or written apart.
macro_rules! digest {
    ($(#[$attribute:meta])* $name:ident) => {
        $(#[$attribute])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name([u8; 32]);

        impl $name {
            pub const fn from_bytes(bytes: [u8; 32]) -> Self {
                Self(bytes)
            }

            pub const fn as_bytes(&self) -> &[u8; 32] {
                &self.0
            }
        }
    };
}

digest!(
    /// The HMAC-SHA-256 of a canonical address under the server's key: it names the address's
    /// code challenge, and counts its requests, with no address in clear.
    #[derive(Debug)]
    AddressDigest
);

digest!(
    /// The HMAC-SHA-256 of a code, bound to its address's digest: what a challenge keeps in
    /// place of the code.
    #[derive(Debug)]
    CodeDigest
);

digest!(
    /// The SHA-256 of a refresh token's text, as sent: what the server keeps in place of the
    /// token.
    #[derive(Debug)]
    TokenHash
);

digest!(
    /// The SHA-256 of a nonce's text, as sent: what the server keeps in place of the nonce, and
    /// what the provider's token carries, in lower-case hex (BAR-16 plan R1).
    #[derive(Debug)]
    NonceDigest
);

digest!(
    /// The HMAC-SHA-256 of a canonical address under the retention key, a key of its own: what
    /// `barras.account_deletions` keeps, so that the proof kept of a deleted account is found by
    /// its address, never kept in clear (BAR-112 plan R3, S9). A type of its own, so that the
    /// sign-in's digest can never be stored in its place.
    RetentionDigest
);

impl fmt::Debug for RetentionDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // It outlives the account, under a key that never changes: a log that held it would let
        // whoever has the key and an address tell that this person was here.
        f.write_str("RetentionDigest(******)")
    }
}

impl NonceDigest {
    /// The digest as the token's `nonce` claim carries it: 64 lower-case hex digits.
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_digest_gives_back_its_bytes() {
        let bytes = [7; 32];
        assert_eq!(AddressDigest::from_bytes(bytes).as_bytes(), &bytes);
        assert_eq!(CodeDigest::from_bytes(bytes).as_bytes(), &bytes);
        assert_eq!(TokenHash::from_bytes(bytes).as_bytes(), &bytes);
        assert_eq!(NonceDigest::from_bytes(bytes).as_bytes(), &bytes);
        assert_eq!(RetentionDigest::from_bytes(bytes).as_bytes(), &bytes);
    }

    #[test]
    fn a_retention_digest_s_debug_shows_no_byte() {
        let digest = RetentionDigest::from_bytes([0xab; 32]);

        assert_eq!(format!("{digest:?}"), "RetentionDigest(******)");
    }

    #[test]
    fn a_nonce_digest_reads_as_lower_case_hex_two_digits_a_byte() {
        let mut bytes = [0; 32];
        bytes[..4].copy_from_slice(&[0x00, 0x0a, 0xb7, 0xff]);
        bytes[31] = 0x01;
        let hex = NonceDigest::from_bytes(bytes).to_hex();
        assert_eq!(
            hex,
            "000ab7ff00000000000000000000000000000000000000000000000000000001"
        );
    }
}
