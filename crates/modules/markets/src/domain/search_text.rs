//! `SearchText`: what a person types to find an instrument (BAR-33 plan R6).

use thiserror::Error;

/// Why a text is not a search. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SearchTextError {
    #[error("a search holds a character other than white space")]
    Empty,
    #[error("a search has at most 64 characters")]
    TooLong,
    #[error("a search holds no control character")]
    ControlCharacter,
}

/// A search, trimmed: 1 to 64 characters, counted as Unicode scalar values, none of them a
/// control character. A store finds it in an instrument's name or symbol, in any case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchText(String);

impl SearchText {
    pub const MAX_LENGTH: usize = 64;

    pub fn new(text: &str) -> Result<Self, SearchTextError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(SearchTextError::Empty);
        }
        if text.chars().count() > Self::MAX_LENGTH {
            return Err(SearchTextError::TooLong);
        }
        if text.chars().any(char::is_control) {
            return Err(SearchTextError::ControlCharacter);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(text: &str) -> Result<String, SearchTextError> {
        SearchText::new(text).map(|search| search.as_str().to_owned())
    }

    #[test]
    fn a_search_is_kept_trimmed_up_to_64_characters() {
        let longest = "é".repeat(64);
        assert_eq!(kept("  bitcoin \t"), Ok("bitcoin".to_owned()));
        assert_eq!(kept(&format!(" {longest} ")), Ok(longest));
    }

    #[test]
    fn white_space_alone_is_empty() {
        for text in ["", " \t\n\u{3000}"] {
            assert_eq!(kept(text), Err(SearchTextError::Empty), "{text:?}");
        }
    }

    #[test]
    fn a_search_past_64_characters_is_too_long() {
        assert_eq!(kept(&"a".repeat(65)), Err(SearchTextError::TooLong));
    }

    #[test]
    fn a_control_character_inside_is_refused() {
        for text in [
            "bit\ncoin",
            "bit\u{0}coin",
            "bit\u{7f}coin",
            "bit\u{85}coin",
        ] {
            let refused = Err(SearchTextError::ControlCharacter);
            assert_eq!(kept(text), refused, "{text:?}");
        }
    }
}
