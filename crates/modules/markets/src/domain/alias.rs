//! `Alias`: a word or a phrase by which a headline names an instrument (BAR-32 spec §3.3, §3.10).

use barras_kernel::InstrumentId;
use thiserror::Error;

/// Why a text is not an alias. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AliasError {
    #[error("an alias has 1 to 64 characters")]
    Length,
    #[error("an alias holds only words of a-z and 0-9, joined by one space")]
    Form,
}

/// A name of an instrument: 1 to 64 characters of `a-z 0-9`, words joined by one space, the form a
/// headline's title takes once folded to lower case without accents. It is read as it is: the
/// CHECK of `barras.instrument_aliases` holds the same rule, so an alias that breaks it is a fault
/// to report.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Alias(String);

impl Alias {
    pub const MAX_LENGTH: usize = 64;

    pub fn new(text: &str) -> Result<Self, AliasError> {
        if !text.is_empty() && !text.split(' ').all(is_word) {
            return Err(AliasError::Form);
        }
        // Every byte is a character of the set by now, so the bytes count the characters.
        if !(1..=Self::MAX_LENGTH).contains(&text.len()) {
            return Err(AliasError::Length);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_word(text: &str) -> bool {
    let is_allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    !text.is_empty() && text.bytes().all(is_allowed)
}

/// An alias and the instrument it names. Two instruments may go by one alias, as a share and its
/// preferred share go by their issuer's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentAlias {
    pub instrument: InstrumentId,
    pub alias: Alias,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alias_is_words_of_lower_case_letters_and_digits_joined_by_one_space() {
        let longest = "9".repeat(64);
        for text in ["bitcoin", "grupo energia de bogota", "4x4 a", "0", &longest] {
            let alias = Alias::new(text).map(|alias| alias.as_str().to_owned());
            assert_eq!(alias, Ok(text.to_owned()));
        }
    }

    #[test]
    fn an_empty_alias_or_one_past_64_characters_has_the_wrong_length() {
        for text in [
            String::new(),
            "a".repeat(65),
            format!("{} b", "a".repeat(63)),
        ] {
            assert_eq!(Alias::new(&text), Err(AliasError::Length), "{text:?}");
        }
    }

    #[test]
    fn an_upper_case_letter_an_accent_a_mark_or_a_loose_space_is_refused() {
        for text in [
            "Bitcoin",
            "éxito",
            "eth-usd",
            " btc",
            "btc ",
            "grupo  sura",
            " ",
            "btc\n",
            "a\tb",
        ] {
            assert_eq!(Alias::new(text), Err(AliasError::Form), "{text:?}");
        }
    }
}
