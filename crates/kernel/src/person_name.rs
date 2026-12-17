//! `PersonName`: the name the app greets a person by (BAR-96 spec §3.4).

use std::fmt;

use thiserror::Error;

/// The most characters a name keeps, counted as Unicode scalar values.
const MAX_LENGTH: usize = 50;

/// The name a person gives in onboarding's first step: trimmed, 1 to 50 characters, none a
/// forbidden character (`is_forbidden`). It is the name the app greets by, not a legal name, so
/// nothing else is checked. `Debug` hides it: a name is personal data, which no log carries.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PersonName(String);

/// Why a text is not a name. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PersonNameError {
    #[error("a name holds a character other than white space")]
    Empty,
    #[error("a name has at most 50 characters")]
    TooLong,
    /// A control character, such as a line break or a tab, a line or paragraph separator, or a
    /// bidirectional control inside the name.
    #[error("a name holds no control character, line separator or bidirectional control")]
    ForbiddenCharacter,
}

/// Whether a name may not hold `c`. A control character or a line or paragraph separator, U+2028
/// and U+2029, which `char::is_control` misses, would break the name across lines; a
/// bidirectional embedding, override or isolate, U+202A to U+202E and U+2066 to U+2069, would show
/// the name, and the text around it, reordered on another screen. The zero-width joiner and
/// non-joiner, U+200D and U+200C, stay: Persian and Indic names and emoji need them.
fn is_forbidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

impl PersonName {
    /// Reads a name as a person typed it, and keeps it trimmed.
    pub fn parse(text: &str) -> Result<Self, PersonNameError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(PersonNameError::Empty);
        }
        if text.chars().count() > MAX_LENGTH {
            return Err(PersonNameError::TooLong);
        }
        if text.chars().any(is_forbidden) {
            return Err(PersonNameError::ForbiddenCharacter);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PersonName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PersonName(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(text: &str) -> Option<PersonNameError> {
        PersonName::parse(text).err()
    }

    #[test]
    fn a_name_is_kept_trimmed() {
        let name = PersonName::parse(" \tAna María\n").unwrap();
        assert_eq!(name.as_str(), "Ana María");
    }

    #[test]
    fn a_name_of_one_character_and_one_of_fifty_are_kept() {
        assert_eq!(PersonName::parse("A").unwrap().as_str(), "A");
        let fifty = "ñ".repeat(50);
        assert_eq!(PersonName::parse(&fifty).unwrap().as_str(), fifty);
    }

    #[test]
    fn a_name_of_fifty_one_characters_is_refused() {
        assert_eq!(refusal(&"a".repeat(51)), Some(PersonNameError::TooLong));
    }

    #[test]
    fn the_length_is_counted_after_the_trim() {
        let padded = format!("   {}   ", "a".repeat(50));
        assert_eq!(PersonName::parse(&padded).unwrap().as_str().len(), 50);
    }

    #[test]
    fn an_emoji_counts_as_its_scalar_values() {
        // A thumb with a skin tone is two scalar values: 25 of them are 50, and one more is 51.
        let thumbs = "👍🏽".repeat(25);
        assert_eq!(PersonName::parse(&thumbs).unwrap().as_str(), thumbs);
        assert_eq!(
            refusal(&format!("{thumbs}a")),
            Some(PersonNameError::TooLong)
        );
    }

    #[test]
    fn a_name_of_white_space_alone_is_empty() {
        for text in ["", " ", "   ", "\t\n", "\u{3000}"] {
            assert_eq!(refusal(text), Some(PersonNameError::Empty), "{text:?}");
        }
    }

    #[test]
    fn a_control_character_inside_the_name_is_refused() {
        for text in [
            "Ana\nMaría",
            "Ana\tMaría",
            "Ana\r\nMaría",
            "Ana\u{7}",
            "\u{0}Ana",
        ] {
            assert_eq!(
                refusal(text),
                Some(PersonNameError::ForbiddenCharacter),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_line_separator_or_a_bidirectional_control_inside_the_name_is_refused() {
        for forbidden in [
            '\u{2028}', '\u{2029}', '\u{202A}', '\u{202C}', '\u{202E}', '\u{2066}', '\u{2067}',
            '\u{2069}',
        ] {
            let text = format!("Ana{forbidden}María");
            assert_eq!(
                refusal(&text),
                Some(PersonNameError::ForbiddenCharacter),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_zero_width_joiner_and_non_joiner_are_kept() {
        // Persian and Indic names need the non-joiner, and an emoji family the joiner.
        for text in ["\u{645}\u{6CC}\u{200C}\u{646}\u{627}", "Ana 👩\u{200D}💻"] {
            assert_eq!(PersonName::parse(text).unwrap().as_str(), text, "{text:?}");
        }
    }

    #[test]
    fn debug_hides_the_name() {
        let name = PersonName::parse("Ana María").unwrap();

        let shown = format!("{name:?}");

        assert_eq!(shown, "PersonName(******)");
    }

    #[test]
    fn a_refusal_never_quotes_the_text() {
        for text in [String::new(), "Secret".repeat(9), "Secret\n".repeat(2)] {
            let message = refusal(&text).unwrap().to_string();
            assert!(!message.contains("Secret"), "{message}");
            assert!(!message.is_empty());
        }
    }
}
