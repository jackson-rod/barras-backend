//! `CeremonyId`, `PasskeyState` and `Ceremony`: a passkey's ceremony, from the options handed out
//! to the answer that finishes it (BAR-95 plan R1, R2).

use std::fmt;

use barras_kernel::UserId;
use thiserror::Error;
use time::Duration;

use super::base64url;

/// How long a ceremony waits for its answer.
pub const CEREMONY_LIFETIME: Duration = Duration::minutes(5);

/// What names a ceremony between its options and its answer: 32 random bytes in base64url without
/// padding, 43 characters. The store keeps it as it is, not digested (BAR-95 plan R1), so `Debug`
/// hides it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct CeremonyId(String);

/// A text that is not a ceremony id's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a ceremony id is 43 characters of base64url without padding")]
pub struct NotACeremonyId;

impl CeremonyId {
    pub fn parse(text: &str) -> Result<Self, NotACeremonyId> {
        if base64url::is_32_bytes(text) {
            Ok(Self(text.to_owned()))
        } else {
            Err(NotACeremonyId)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for CeremonyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CeremonyId(..)")
    }
}

/// The passkey library's state of a ceremony, which identity keeps and hands back but never
/// reads: a text that is not empty. It holds the challenge, so `Debug` hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct PasskeyState(String);

/// An empty text, which no passkey library writes as its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a passkey state is a text that is not empty")]
pub struct NotAPasskeyState;

impl PasskeyState {
    pub fn new(text: String) -> Result<Self, NotAPasskeyState> {
        if text.is_empty() {
            Err(NotAPasskeyState)
        } else {
            Ok(Self(text))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PasskeyState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasskeyState(..)")
    }
}

/// What a ceremony is for: a registration, of a passkey for its user, or a sign-in, by whichever
/// passkey answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CeremonyKind {
    Registration(UserId),
    SignIn,
}

/// A ceremony as it waits for its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ceremony {
    pub kind: CeremonyKind,
    pub state: PasskeyState,
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0189-_Q";

    #[test]
    fn forty_three_characters_of_base64url_are_a_ceremony_id() {
        assert_eq!(CeremonyId::parse(ID).unwrap().as_str(), ID);
    }

    #[test]
    fn another_length_padding_or_alphabet_is_refused() {
        let padded = format!("{}=", &ID[..42]);
        let standard = format!("{}+", &ID[..42]);
        for text in ["", &ID[..42], &format!("{ID}A"), &padded, &standard] {
            assert_eq!(CeremonyId::parse(text), Err(NotACeremonyId), "{text:?}");
        }
    }

    #[test]
    fn a_state_is_any_text_but_the_empty_one() {
        assert_eq!(PasskeyState::new("{}".to_owned()).unwrap().as_str(), "{}");
        assert_eq!(PasskeyState::new(String::new()), Err(NotAPasskeyState));
    }

    #[test]
    fn debug_hides_the_id_and_the_state() {
        let ceremony = Ceremony {
            kind: CeremonyKind::SignIn,
            state: PasskeyState::new("challenge".to_owned()).unwrap(),
        };
        let shown = format!("{:?} {ceremony:?}", CeremonyId::parse(ID).unwrap());
        assert!(
            !shown.contains(ID) && !shown.contains("challenge"),
            "{shown}"
        );
    }
}
