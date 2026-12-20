//! `DeviceName`: what the app calls the phone a session or a passkey comes from (BAR-97 spec §3.5).

use std::fmt;

use barras_kernel::{WrittenNameError, written_name};
use thiserror::Error;

/// The most characters a device's name keeps, counted as Unicode scalar values.
const MAX_LENGTH: usize = 64;

/// The phone's model as the app reads it: trimmed, 1 to 64 characters, none a forbidden character
/// (`written_name`). Nothing vouches for it: whoever signs in writes it, so it only helps a person
/// tell their own devices apart. `Debug` hides it: many phones carry their owner's name, which no
/// log does.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DeviceName(String);

/// Why a text is not a device's name. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum DeviceNameError {
    #[error("a device's name holds a character other than white space")]
    Empty,
    #[error("a device's name has at most 64 characters")]
    TooLong,
    /// A control character, such as a line break or a tab, a line or paragraph separator, or a
    /// bidirectional control inside the name.
    #[error("a device's name holds no control character, line separator or bidirectional control")]
    ForbiddenCharacter,
}

impl DeviceName {
    /// Reads a device's name as the app sent it, and keeps it trimmed.
    pub fn parse(text: &str) -> Result<Self, DeviceNameError> {
        let text = written_name(text, MAX_LENGTH).map_err(|error| match error {
            WrittenNameError::Empty => DeviceNameError::Empty,
            WrittenNameError::TooLong => DeviceNameError::TooLong,
            WrittenNameError::ForbiddenCharacter => DeviceNameError::ForbiddenCharacter,
        })?;
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for DeviceName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceName(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(text: &str) -> Option<DeviceNameError> {
        DeviceName::parse(text).err()
    }

    #[test]
    fn a_name_is_kept_trimmed() {
        let name = DeviceName::parse(" \tPixel 9 Pro\n").unwrap();
        assert_eq!(name.as_str(), "Pixel 9 Pro");
    }

    #[test]
    fn a_name_of_one_character_and_one_of_sixty_four_are_kept() {
        assert_eq!(DeviceName::parse("X").unwrap().as_str(), "X");
        let longest = "ñ".repeat(64);
        assert_eq!(DeviceName::parse(&longest).unwrap().as_str(), longest);
    }

    #[test]
    fn a_name_of_sixty_five_characters_is_refused() {
        assert_eq!(refusal(&"ñ".repeat(65)), Some(DeviceNameError::TooLong));
    }

    #[test]
    fn a_name_of_white_space_alone_is_empty() {
        for text in ["", "   ", "\t\n", "\u{3000}"] {
            assert_eq!(refusal(text), Some(DeviceNameError::Empty), "{text:?}");
        }
    }

    #[test]
    fn a_forbidden_character_inside_the_name_is_refused() {
        for text in ["Pixel\n9", "Pixel\u{2028}9", "Pixel\u{202E}9"] {
            assert_eq!(
                refusal(text),
                Some(DeviceNameError::ForbiddenCharacter),
                "{text:?}"
            );
        }
    }

    #[test]
    fn debug_hides_the_name() {
        let name = DeviceName::parse("Pixel 9 Pro").unwrap();

        assert_eq!(format!("{name:?}"), "DeviceName(******)");
    }

    #[test]
    fn a_refusal_never_quotes_the_text() {
        for text in [String::new(), "Secret".repeat(11), "Secret\n".repeat(2)] {
            let message = refusal(&text).unwrap().to_string();
            assert!(!message.contains("Secret"), "{message}");
            assert!(!message.is_empty());
        }
    }
}
