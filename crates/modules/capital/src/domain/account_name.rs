//! `AccountName`: the name a person gives an account (BAR-22 spec §3.4).

use std::fmt;

use barras_kernel::{WrittenNameError, written_name};

/// The most characters a name keeps, counted as Unicode scalar values.
const MAX_LENGTH: usize = 64;

/// The name a person writes for an account, by the rule of a person's own name at 64
/// characters (BAR-23 plan R3). `Debug` hides it: a person may write in it what no log carries.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct AccountName(String);

impl AccountName {
    /// Reads a name as a person typed it, and keeps it trimmed.
    pub fn parse(text: &str) -> Result<Self, WrittenNameError> {
        Ok(Self(written_name(text, MAX_LENGTH)?.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AccountName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccountName(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_of_64_characters_is_kept_and_one_of_65_refused() {
        let longest = "ñ".repeat(64);
        assert_eq!(AccountName::parse(&longest).unwrap().as_str(), longest);
        let refused = AccountName::parse(&"ñ".repeat(65));
        assert_eq!(refused, Err(WrittenNameError::TooLong));
    }

    #[test]
    fn the_name_is_kept_trimmed() {
        let name = AccountName::parse("  Ahorros Bancolombia \n").unwrap();
        assert_eq!(name.as_str(), "Ahorros Bancolombia");
    }

    #[test]
    fn white_space_alone_is_refused() {
        assert_eq!(AccountName::parse(" \t "), Err(WrittenNameError::Empty));
    }

    #[test]
    fn a_control_a_separator_or_a_bidirectional_control_is_refused() {
        for text in ["Ahorros\tUSD", "Ahorros\u{2029}USD", "Ahorros\u{202E}USD"] {
            let refused = AccountName::parse(text);
            assert_eq!(
                refused,
                Err(WrittenNameError::ForbiddenCharacter),
                "{text:?}"
            );
        }
    }

    #[test]
    fn debug_hides_the_name() {
        let name = AccountName::parse("Ahorros").unwrap();
        assert_eq!(format!("{name:?}"), "AccountName(******)");
    }
}
