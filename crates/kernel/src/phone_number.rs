//! `PhoneNumber`: a phone number in the shape of E.164 (BAR-96 spec §3.4).

use std::fmt;
use std::ops::RangeInclusive;

use thiserror::Error;

/// How many digits follow the `+`: E.164 allows at most 15, and no country's numbers are
/// shorter than 7.
const DIGITS: RangeInclusive<usize> = 7..=15;

/// A phone number as `+`, then 7 to 15 ASCII digits, the first not 0, as `+573001234567`. Nothing
/// checks it against a country's numbering plan, and nothing trims it: the app sends it in this
/// shape. `Debug` hides it: a phone number is personal data, which no log carries.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PhoneNumber(String);

/// Why a text is not a phone number. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PhoneNumberError {
    #[error("a phone number is `+`, then 7 to 15 digits, the first not 0")]
    Form,
}

impl PhoneNumber {
    pub fn parse(text: &str) -> Result<Self, PhoneNumberError> {
        let digits = text.strip_prefix('+').ok_or(PhoneNumberError::Form)?;
        // The length is in bytes, which counts the digits once every byte is an ASCII digit.
        let in_shape = DIGITS.contains(&digits.len())
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && !digits.starts_with('0');
        if !in_shape {
            return Err(PhoneNumberError::Form);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PhoneNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PhoneNumber(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_and_fifteen_digits_after_the_plus_are_kept() {
        for text in ["+5730012", "+573001234567", "+123456789012345"] {
            assert_eq!(PhoneNumber::parse(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            "+",
            // 6 and 16 digits.
            "+573001",
            "+5730012345678901",
            // A leading 0.
            "+0573001234",
            // No `+`, or two.
            "573001234567",
            "++573001234567",
            "00573001234567",
            // A space or a dash, inside or around, since nothing is trimmed.
            "+57 3001234567",
            "+57-3001234567",
            " +573001234567",
            "+573001234567 ",
            "+573001234567\n",
            // Digits that are not ASCII.
            "+٥٧٣٠٠١٢٣٤",
            "+５７３００１２３４",
            "+57300123a4",
        ] {
            assert_eq!(
                PhoneNumber::parse(text),
                Err(PhoneNumberError::Form),
                "{text:?}"
            );
        }
    }

    #[test]
    fn debug_hides_the_number() {
        let number = PhoneNumber::parse("+573001234567").unwrap();

        let shown = format!("{number:?}");

        assert_eq!(shown, "PhoneNumber(******)");
    }

    #[test]
    fn a_refusal_never_quotes_the_text() {
        let message = PhoneNumber::parse("+0573001234").unwrap_err().to_string();
        assert!(!message.contains("0573"), "{message}");
    }
}
