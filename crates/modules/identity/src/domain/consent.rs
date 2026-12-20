//! `ConsentVersion` and `Consent`: the text a person accepts before any address is used
//! (BAR-14 spec §3.1).

use thiserror::Error;
use time::OffsetDateTime;

/// The longest version name.
const MAX_LENGTH: usize = 32;

/// The name of a version of the consent's text, such as `draft-1`: 1 to 32 characters of
/// `a-z`, `0-9`, `.` and `-`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConsentVersion(String);

/// A text that is not a version name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a consent version is 1 to 32 characters of a-z, 0-9, `.` and `-`")]
pub struct NotAConsentVersion;

impl ConsentVersion {
    pub fn parse(text: &str) -> Result<Self, NotAConsentVersion> {
        let allowed = |byte: u8| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-'
        };
        if (1..=MAX_LENGTH).contains(&text.len()) && text.bytes().all(allowed) {
            Ok(Self(text.to_owned()))
        } else {
            Err(NotAConsentVersion)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A published version of the consent: what a person reads, and since when it is the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consent {
    pub version: ConsentVersion,
    pub text: String,
    pub published_at: OffsetDateTime,
}

/// A version of the consent a person accepted: the text they read then, when they first accepted
/// it, and whether it is the version a person must accept today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedConsent {
    pub version: ConsentVersion,
    pub text: String,
    pub accepted_at: OffsetDateTime,
    pub current: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_of_lower_case_letters_digits_dots_and_hyphens_is_a_version() {
        for text in ["draft-1", "2027.1", "v", &"a".repeat(32)] {
            assert_eq!(ConsentVersion::parse(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn anything_else_is_refused() {
        let too_long = "a".repeat(33);
        for text in ["", "Draft-1", "draft 1", "draft_1", "borrador-ñ", &too_long] {
            assert_eq!(
                ConsentVersion::parse(text),
                Err(NotAConsentVersion),
                "{text}"
            );
        }
    }
}
