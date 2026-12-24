//! `Name`: the name a person gives an account, an investment or a category of their own
//! (BAR-22 spec §3.4, §3.5; BAR-43 spec §3.4).

use std::fmt;

use barras_kernel::{WrittenNameError, written_name};

/// The most characters a name keeps, counted as Unicode scalar values.
const MAX_LENGTH: usize = 64;

/// The name a person writes for what they hold or for a category of their own, by the rule of a person's own name at 64
/// characters (BAR-23 plan R3). `Debug` hides it: a person may write in it what no log carries.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Name(String);

impl Name {
    /// Reads a name as a person typed it, and keeps it trimmed.
    pub fn parse(text: &str) -> Result<Self, WrittenNameError> {
        Ok(Self(written_name(text, MAX_LENGTH)?.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Name(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_of_64_characters_is_kept_and_one_of_65_refused() {
        let longest = "ñ".repeat(64);
        assert_eq!(Name::parse(&longest).unwrap().as_str(), longest);
        let refused = Name::parse(&"ñ".repeat(65));
        assert_eq!(refused, Err(WrittenNameError::TooLong));
    }

    #[test]
    fn the_name_is_kept_trimmed() {
        let name = Name::parse("  Ahorros Bancolombia \n").unwrap();
        assert_eq!(name.as_str(), "Ahorros Bancolombia");
    }

    #[test]
    fn white_space_alone_is_refused() {
        assert_eq!(Name::parse(" \t "), Err(WrittenNameError::Empty));
    }

    #[test]
    fn a_control_a_separator_or_a_bidirectional_control_is_refused() {
        for text in ["Ahorros\tUSD", "Ahorros\u{2029}USD", "Ahorros\u{202E}USD"] {
            let refused = Name::parse(text);
            assert_eq!(
                refused,
                Err(WrittenNameError::ForbiddenCharacter),
                "{text:?}"
            );
        }
    }

    #[test]
    fn debug_hides_the_name() {
        let name = Name::parse("Ahorros").unwrap();
        assert_eq!(format!("{name:?}"), "Name(******)");
    }
}
