//! `Note`: what a person writes beside a transaction (BAR-43 spec §3.2).

use std::fmt;

use barras_kernel::{WrittenNameError, written_name};

/// The most characters a note keeps, counted as Unicode scalar values.
const MAX_LENGTH: usize = 200;

/// A line a person writes about a transaction, by the rule of a written name at 200 characters.
/// Their own words, which may say anything: `Debug` hides them, and no log carries them.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Note(String);

impl Note {
    /// Reads a note as a person typed it, and keeps it trimmed.
    pub fn parse(text: &str) -> Result<Self, WrittenNameError> {
        Ok(Self(written_name(text, MAX_LENGTH)?.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Note(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_of_200_characters_once_trimmed_is_kept_and_one_of_201_refused() {
        let longest = "ñ".repeat(200);
        let note = Note::parse(&format!("  {longest}\n")).unwrap();
        assert_eq!(note.as_str(), longest);
        let refused = Note::parse(&"ñ".repeat(201));
        assert_eq!(refused, Err(WrittenNameError::TooLong));
    }

    #[test]
    fn white_space_alone_is_no_note() {
        assert_eq!(Note::parse(" \t "), Err(WrittenNameError::Empty));
    }

    #[test]
    fn a_control_character_is_refused() {
        for text in ["a\0b", "a\nb", "a\u{202E}b"] {
            let refused = Note::parse(text);
            assert_eq!(refused, Err(WrittenNameError::ForbiddenCharacter));
        }
    }

    #[test]
    fn debug_hides_the_note() {
        let note = Note::parse("Regalo de Ana").unwrap();
        assert_eq!(format!("{note:?}"), "Note(******)");
    }
}
