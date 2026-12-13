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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_digest_gives_back_its_bytes() {
        let bytes = [7; 32];
        assert_eq!(AddressDigest::from_bytes(bytes).as_bytes(), &bytes);
        assert_eq!(CodeDigest::from_bytes(bytes).as_bytes(), &bytes);
        assert_eq!(TokenHash::from_bytes(bytes).as_bytes(), &bytes);
    }
}
