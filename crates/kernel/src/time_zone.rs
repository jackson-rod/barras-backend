//! `TimeZone`: the name of a time zone, as the IANA database writes it (BAR-43 spec §3.5).

use std::borrow::Cow;
use std::ops::RangeInclusive;

use thiserror::Error;

/// How many characters a name has. The longest of the IANA database has 32.
const LENGTH: RangeInclusive<usize> = 1..=64;

/// A name in the shape of the IANA database's, as `America/Bogota`: 1 to 64 characters of
/// `A-Z a-z 0-9 _ + - /`. The shape alone: whether the name exists is Postgres's to say, which
/// groups by it, so the check and the grouping cannot disagree.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TimeZone(Cow<'static, str>);

/// Why a text is not the name of a time zone. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TimeZoneError {
    #[error("a time zone is 1 to 64 characters of `A-Z a-z 0-9 _ + - /`")]
    Form,
}

impl TimeZone {
    /// The zone of a person whose app has sent none.
    pub const DEFAULT: Self = Self(Cow::Borrowed("America/Bogota"));

    pub fn parse(text: &str) -> Result<Self, TimeZoneError> {
        // The length is in bytes, which counts the characters once every byte is ASCII.
        let in_shape = LENGTH.contains(&text.len())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_+-/".contains(&byte));
        if !in_shape {
            return Err(TimeZoneError::Form);
        }
        Ok(Self(Cow::Owned(text.to_owned())))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_the_shape_is_kept_as_written() {
        let longest = "a".repeat(64);
        for text in [
            "America/Bogota",
            "America/Argentina/Buenos_Aires",
            "America/Port-au-Prince",
            "Etc/GMT+5",
            "UTC",
            "Z",
            &longest,
        ] {
            assert_eq!(TimeZone::parse(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn anything_else_is_refused() {
        let too_long = "a".repeat(65);
        for text in [
            "",
            &too_long,
            "America/Bogota ",
            "America Bogota",
            "America/Bogota\n",
            "America/Bogotá",
            "UTC;",
            "<-05>5",
            "America.Bogota",
        ] {
            assert_eq!(TimeZone::parse(text), Err(TimeZoneError::Form), "{text:?}");
        }
    }

    #[test]
    fn the_default_is_bogota_and_in_the_shape() {
        assert_eq!(TimeZone::parse("America/Bogota"), Ok(TimeZone::DEFAULT));
    }

    #[test]
    fn a_refusal_never_quotes_the_text() {
        let message = TimeZone::parse("Mars Olympus").unwrap_err().to_string();
        assert!(!message.contains("Olympus"), "{message}");
    }
}
