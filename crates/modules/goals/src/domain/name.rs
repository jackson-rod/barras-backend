//! `GoalName`: what a person calls something they save for (BAR-50 spec §3.2).

use std::fmt;

use barras_kernel::{WrittenNameError, written_name};

/// The most characters a name keeps, counted as Unicode scalar values.
const MAX_LENGTH: usize = 60;

/// The name of a goal, by the rule of every name a person writes. `Debug` hides it: what a person
/// saves for is theirs alone.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct GoalName(String);

impl GoalName {
    /// Reads a name as a person typed it, and keeps it trimmed.
    pub fn parse(text: &str) -> Result<Self, WrittenNameError> {
        Ok(Self(written_name(text, MAX_LENGTH)?.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for GoalName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GoalName(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_has_1_to_60_characters_once_trimmed() {
        let longest = "ñ".repeat(60);
        let kept = GoalName::parse(&format!("  {longest} ")).unwrap();
        assert_eq!(kept.as_str(), longest);
        for (text, refusal) in [
            ("ñ".repeat(61), WrittenNameError::TooLong),
            (" \t ".to_owned(), WrittenNameError::Empty),
            (
                "Viaje\na Cali".to_owned(),
                WrittenNameError::ForbiddenCharacter,
            ),
        ] {
            assert_eq!(GoalName::parse(&text), Err(refusal));
        }
    }

    #[test]
    fn debug_hides_the_name() {
        let name = GoalName::parse("Viaje").unwrap();
        assert_eq!(format!("{name:?}"), "GoalName(******)");
    }
}
