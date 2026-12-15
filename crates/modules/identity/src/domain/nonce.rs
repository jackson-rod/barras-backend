//! `Nonce`: the value of one use that binds an Apple or Google ID token to the sign-in that asked
//! for it (BAR-14 spec §3.6; BAR-16 plan R1).

use std::fmt;

use thiserror::Error;
use time::{Duration, OffsetDateTime};

use super::base64url;

/// A nonce as the app holds it: 32 random bytes in base64url without padding, 43 characters.
/// The provider's token carries its digest, never the nonce itself, and the server keeps the
/// digest alone. `Debug` hides it, so that no log shows a live one.
#[derive(Clone, PartialEq, Eq)]
pub struct Nonce(String);

/// A text that is not a nonce's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a nonce is 43 characters of base64url without padding")]
pub struct NotANonce;

impl Nonce {
    /// How long a nonce stays live once issued (BAR-14 spec §3.6).
    pub const LIFETIME: Duration = Duration::minutes(10);

    pub fn parse(text: &str) -> Result<Self, NotANonce> {
        if base64url::is_32_bytes(text) {
            Ok(Self(text.to_owned()))
        } else {
            Err(NotANonce)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Nonce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Nonce(..)")
    }
}

/// A nonce issued, and the time it stops being accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedNonce {
    pub nonce: Nonce,
    pub expires_at: OffsetDateTime,
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONCE: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0189-_Q";

    #[test]
    fn forty_three_characters_of_base64url_are_a_nonce() {
        assert_eq!(Nonce::parse(NONCE).unwrap().as_str(), NONCE);
    }

    #[test]
    fn another_length_or_alphabet_is_refused() {
        let padded = format!("{}=", &NONCE[..42]);
        for text in ["", &NONCE[..42], &format!("{NONCE}A"), &padded] {
            assert_eq!(Nonce::parse(text), Err(NotANonce), "{text:?}");
        }
    }

    #[test]
    fn debug_hides_the_nonce() {
        let shown = format!("{:?}", Nonce::parse(NONCE).unwrap());
        assert_eq!(shown, "Nonce(..)");
    }
}
