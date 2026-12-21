//! The bearer token a provider's POST carries, kept out of every log.

use std::fmt;

use reqwest::header::HeaderValue;
use thiserror::Error;

/// The token a provider's POST sends as `Authorization: Bearer <token>` (BAR-31 plan S5), built
/// from the value the composition root hands over. Its `Debug` shows `******`, and its header
/// value is marked sensitive, so that no log of reqwest's or hyper's shows it.
pub struct BearerToken(HeaderValue);

impl BearerToken {
    /// The token `token`, which must be a `b64token` of RFC 6750 §2.1: letters, digits and
    /// `- . _ ~ + /`, at least one, then any `=`. Any other is refused, naming no part of it.
    pub fn new(token: String) -> Result<Self, NotABearerToken> {
        if !is_b64token(&token) {
            return Err(NotABearerToken);
        }
        let mut value =
            HeaderValue::try_from(format!("Bearer {token}")).map_err(|_| NotABearerToken)?;
        value.set_sensitive(true);
        Ok(Self(value))
    }

    /// The value of the `Authorization` header, marked sensitive.
    pub(crate) fn header(&self) -> &HeaderValue {
        &self.0
    }
}

impl fmt::Debug for BearerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BearerToken(******)")
    }
}

/// A bearer token that is not a `b64token` of RFC 6750.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("a bearer token must be one or more letters, digits or `- . _ ~ + /`, then any `=`")]
pub struct NotABearerToken;

/// Whether `token` is a `b64token`: `1*( ALPHA / DIGIT / "-" / "." / "_" / "~" / "+" / "/" ) *"="`.
fn is_b64token(token: &str) -> bool {
    let body = token.trim_end_matches('=');
    !body.is_empty()
        && body
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~+/".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_header_says_bearer_then_the_token_and_is_marked_sensitive() {
        let token = BearerToken::new("test-robot-token".to_owned()).unwrap();

        assert_eq!(token.header(), "Bearer test-robot-token");
        assert!(token.header().is_sensitive());
    }

    #[test]
    fn its_debug_shows_no_part_of_the_token() {
        let token = BearerToken::new("test-robot-token".to_owned()).unwrap();

        assert_eq!(format!("{token:?}"), "BearerToken(******)");
    }

    #[test]
    fn every_character_of_a_b64token_is_taken() {
        let token = BearerToken::new("AZaz09-._~+/==".to_owned()).unwrap();

        assert_eq!(token.header(), "Bearer AZaz09-._~+/==");
    }

    #[test]
    fn a_token_that_is_not_a_b64token_is_refused() {
        for refused in [
            "",
            "==",
            "=abc",
            "ab=c",
            "two words",
            "line\nbreak",
            "tab\there",
            "año",
            "semi;colon",
        ] {
            let error = BearerToken::new(refused.to_owned()).unwrap_err();

            assert_eq!(error, NotABearerToken, "{refused:?}");
        }
    }
}
