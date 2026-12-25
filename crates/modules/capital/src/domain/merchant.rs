//! `Merchant`: who was paid, as a source printed it (BAR-43 spec §3.9, §3.10).

use std::fmt;

use barras_kernel::{WrittenNameError, written_name};

/// The most characters a merchant keeps, counted as Unicode scalar values.
const MAX_LENGTH: usize = 64;

/// The name of a shop or of a person who was paid, by the rule of a written name at 64 characters.
/// It says where someone was and what they bought: `Debug` hides it, and no log carries it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Merchant(String);

impl Merchant {
    /// Reads a merchant as a source has it, and keeps it trimmed.
    pub fn parse(text: &str) -> Result<Self, WrittenNameError> {
        Ok(Self(written_name(text, MAX_LENGTH)?.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Merchant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Merchant(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merchant_of_64_characters_once_trimmed_is_kept_and_one_of_65_refused() {
        let longest = "ñ".repeat(64);
        let merchant = Merchant::parse(&format!(" {longest}\n")).unwrap();
        assert_eq!(merchant.as_str(), longest);
        let refused = Merchant::parse(&"ñ".repeat(65));
        assert_eq!(refused, Err(WrittenNameError::TooLong));
    }

    #[test]
    fn a_control_character_and_nothing_at_all_are_refused() {
        let refused = Merchant::parse("Tienda\u{0}");
        assert_eq!(refused, Err(WrittenNameError::ForbiddenCharacter));
        assert_eq!(Merchant::parse(" "), Err(WrittenNameError::Empty));
    }

    #[test]
    fn debug_hides_the_merchant() {
        let merchant = Merchant::parse("Droguería San Jorge").unwrap();
        assert_eq!(format!("{merchant:?}"), "Merchant(******)");
    }
}
