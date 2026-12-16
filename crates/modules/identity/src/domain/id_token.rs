//! `IdToken`: the signed JWT that Apple or Google hands the app at sign-in (ADR-0038).

use std::fmt;

use thiserror::Error;

/// The most characters an ID token may have (BAR-16 plan R9): Apple's and Google's are about
/// a thousand, and the bound keeps the verifier's work small.
const MAX_LENGTH: usize = 8_192;

/// An ID token as the app sends it, unread: the verifier checks it, and nothing keeps it.
/// `Debug` hides it, since it vouches for its person until it expires.
#[derive(Clone, PartialEq, Eq)]
pub struct IdToken(String);

/// A text that is not an ID token's length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("an ID token is 1 to 8,192 characters")]
pub struct NotAnIdToken;

impl IdToken {
    pub fn parse(text: &str) -> Result<Self, NotAnIdToken> {
        if (1..=MAX_LENGTH).contains(&text.chars().count()) {
            Ok(Self(text.to_owned()))
        } else {
            Err(NotAnIdToken)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for IdToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IdToken(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_to_8192_characters_are_a_token() {
        for text in ["a".to_owned(), "a".repeat(8_192), "é".repeat(8_192)] {
            assert_eq!(IdToken::parse(&text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn none_or_more_are_refused() {
        for text in [String::new(), "a".repeat(8_193), "é".repeat(8_193)] {
            assert_eq!(IdToken::parse(&text), Err(NotAnIdToken), "{}", text.len());
        }
    }

    #[test]
    fn debug_hides_the_token() {
        let shown = format!("{:?}", IdToken::parse("eyJ.eyJ.sig").unwrap());
        assert_eq!(shown, "IdToken(..)");
    }
}
