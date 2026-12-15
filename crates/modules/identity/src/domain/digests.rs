//! The digests that stand for a secret or an address in storage (BAR-14 spec §3.2, §3.5): 32
//! opaque bytes each, one type per use, so that one is never passed for another.

/// Defines a digest: a newtype over 32 bytes.
macro_rules! digest {
    ($(#[$attribute:meta])* $name:ident) => {
        $(#[$attribute])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    AddressDigest
);

digest!(
    /// The HMAC-SHA-256 of a code, bound to its address's digest: what a challenge keeps in
    /// place of the code.
    CodeDigest
);

digest!(
    /// The SHA-256 of a refresh token's text, as sent: what the server keeps in place of the
    /// token.
    TokenHash
);

digest!(
    /// The SHA-256 of a nonce's text, as sent: what the server keeps in place of the nonce, and
    /// what the provider's token carries, in lower-case hex (BAR-16 plan R1).
    NonceDigest
);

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
