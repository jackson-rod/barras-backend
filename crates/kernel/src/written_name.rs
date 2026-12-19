//! The rule of a name a person writes, such as their own or an account's (BAR-23 plan R3).

use thiserror::Error;

/// Why a text is not a written name. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum WrittenNameError {
    #[error("a name holds a character other than white space")]
    Empty,
    #[error("a name has more characters than its limit")]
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

/// Reads a name as a person typed it: trimmed, then 1 to `max_length` characters, counted as
/// Unicode scalar values, none a forbidden character (`is_forbidden`). Answers the trimmed text.
pub fn written_name(text: &str, max_length: usize) -> Result<&str, WrittenNameError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(WrittenNameError::Empty);
    }
    if text.chars().count() > max_length {
        return Err(WrittenNameError::TooLong);
    }
    if text.chars().any(is_forbidden) {
        return Err(WrittenNameError::ForbiddenCharacter);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_kept_trimmed_up_to_its_limit() {
        assert_eq!(written_name("  Ahorros  ", 7), Ok("Ahorros"));
        assert_eq!(written_name("👩‍👩‍👧", 5), Ok("👩‍👩‍👧"));
    }

    #[test]
    fn a_name_past_its_limit_is_too_long() {
        assert_eq!(written_name("Ahorros", 6), Err(WrittenNameError::TooLong));
    }

    #[test]
    fn white_space_alone_is_empty() {
        assert_eq!(written_name(" \t\u{3000}", 5), Err(WrittenNameError::Empty));
    }

    #[test]
    fn a_control_a_separator_or_a_bidirectional_control_is_forbidden() {
        for text in ["a\nb", "a\u{2028}b", "a\u{202E}b", "a\u{2069}b"] {
            assert_eq!(
                written_name(text, 5),
                Err(WrittenNameError::ForbiddenCharacter),
                "{text:?}"
            );
        }
    }
}
