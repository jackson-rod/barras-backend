//! `Symbol`: an instrument's name in a channel and on the screen (BAR-32 spec §3.4).

use thiserror::Error;

/// Why a text is not a symbol. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SymbolError {
    #[error("a symbol has 1 to 32 characters")]
    Length,
    #[error("a symbol holds only A-Z, 0-9, '.', '-' and '_'")]
    Character,
}

/// An instrument's symbol: 1 to 32 characters of `A-Z 0-9 . - _`, as `BTC-USD` or `PFCIBEST`,
/// the form `market:{symbol}` takes. It is read as it is, neither trimmed nor put in upper case:
/// the catalog's CHECK holds the same rule, so a symbol that breaks it is a fault to report.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Symbol(String);

impl Symbol {
    pub const MAX_LENGTH: usize = 32;

    pub fn new(text: &str) -> Result<Self, SymbolError> {
        if !text.bytes().all(is_allowed) {
            return Err(SymbolError::Character);
        }
        // Every byte is a character of the set by now, so the bytes count the characters.
        if !(1..=Self::MAX_LENGTH).contains(&text.len()) {
            return Err(SymbolError::Length);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_allowed(byte: u8) -> bool {
    byte.is_ascii_uppercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_symbol_is_1_to_32_characters_of_its_set() {
        let longest = "9".repeat(32);
        for text in ["BTC-USD", "PFCIBEST", "BRK.B", "X_1", "A", longest.as_str()] {
            let symbol = Symbol::new(text).map(|symbol| symbol.as_str().to_owned());
            assert_eq!(symbol, Ok(text.to_owned()));
        }
    }

    #[test]
    fn an_empty_symbol_or_one_past_32_characters_has_the_wrong_length() {
        assert_eq!(Symbol::new(""), Err(SymbolError::Length));
        assert_eq!(Symbol::new(&"A".repeat(33)), Err(SymbolError::Length));
    }

    #[test]
    fn a_lower_case_letter_a_space_or_another_mark_is_refused() {
        for text in ["btc-usd", "BTC USD", " BTC", "BTC/USD", "ÑU", "BTC\n"] {
            assert_eq!(Symbol::new(text), Err(SymbolError::Character), "{text:?}");
        }
    }
}
