//! `RefreshToken`: what renews a session's access token (BAR-14 spec §3.5).

use std::fmt;

use thiserror::Error;

/// The length of 32 bytes in base64url without padding.
const LENGTH: usize = 43;

/// A refresh token as the app holds it: 32 random bytes in base64url without padding, 43
/// characters. The server keeps its hash alone. `Debug` hides it, so that no log shows one.
#[derive(Clone, PartialEq, Eq)]
pub struct RefreshToken(String);

/// A text that is not a refresh token's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a refresh token is 43 characters of base64url without padding")]
pub struct NotARefreshToken;

impl RefreshToken {
    pub fn parse(text: &str) -> Result<Self, NotARefreshToken> {
        let base64url = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
        if text.len() == LENGTH && text.bytes().all(base64url) {
            Ok(Self(text.to_owned()))
        } else {
            Err(NotARefreshToken)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RefreshToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RefreshToken(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0189-_Q";

    #[test]
    fn forty_three_characters_of_base64url_are_a_token() {
        assert_eq!(RefreshToken::parse(TOKEN).unwrap().as_str(), TOKEN);
    }

    #[test]
    fn another_length_or_alphabet_is_refused() {
        let padded = format!("{}=", &TOKEN[..42]);
        let standard = format!("{}+/", &TOKEN[..41]);
        let spaced = format!(" {}", &TOKEN[..42]);
        for text in [
            "",
            &TOKEN[..42],
            &format!("{TOKEN}A"),
            &padded,
            &standard,
            &spaced,
        ] {
            assert_eq!(RefreshToken::parse(text), Err(NotARefreshToken), "{text:?}");
        }
    }

    #[test]
    fn debug_hides_the_token() {
        let shown = format!("{:?}", RefreshToken::parse(TOKEN).unwrap());
        assert_eq!(shown, "RefreshToken(..)");
    }
}
