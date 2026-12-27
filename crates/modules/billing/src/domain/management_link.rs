//! `ManagementLink`: where a person manages or cancels their subscription in its store.

use thiserror::Error;

const MAX_LENGTH: usize = 2048;

/// An `https` address the app opens. RevenueCat gives it, and the server never follows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagementLink(String);

/// Why a text is not such a link. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("expected an https address of at most 2048 printable ASCII characters")]
pub struct ManagementLinkError;

impl ManagementLink {
    pub fn parse(text: &str) -> Result<Self, ManagementLinkError> {
        let has_host = text
            .strip_prefix("https://")
            .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_alphanumeric()));
        let printable = text.chars().all(|character| character.is_ascii_graphic());
        if has_host && printable && text.len() <= MAX_LENGTH {
            Ok(Self(text.to_owned()))
        } else {
            Err(ManagementLinkError)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_https_address_is_a_link() {
        let longest = format!("https://{}", "a".repeat(MAX_LENGTH - 8));
        for text in ["https://apps.apple.com/account/subscriptions", &longest] {
            assert_eq!(ManagementLink::parse(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn anything_else_is_not() {
        let too_long = format!("https://{}", "a".repeat(MAX_LENGTH - 7));
        for text in [
            "",
            "https://",
            "https:///path",
            "http://apps.apple.com",
            "javascript:alert(1)",
            "https://apps.apple.com/a b",
            &too_long,
        ] {
            assert_eq!(ManagementLink::parse(text), Err(ManagementLinkError));
        }
    }
}
