//! `PushToken`: the address of one installation of the app, which Expo's push service gives the
//! phone (BAR-97 spec §3.15; BAR-31 plan R1, S1).

use std::fmt;

use thiserror::Error;

/// The forms the app's tokens take: `getExpoPushTokenAsync` gives the first today, and Expo's
/// own check takes the second too.
const PREFIXES: [&str; 2] = ["ExponentPushToken[", "ExpoPushToken["];

/// The most characters a token has, its prefix and brackets included.
const MAX_LENGTH: usize = 200;

/// A push token: `ExponentPushToken[` or `ExpoPushToken[`, then 1 or more printable ASCII
/// characters other than a space, `[` and `]`, then `]`, at most 200 characters in all. Whoever
/// holds one can send to that phone, so `Debug` hides it and only `as_str` hands it over, to the
/// adapters that store it or send to it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PushToken(String);

/// Why a text is not a push token. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PushTokenError {
    #[error("a push token has at most 200 characters")]
    TooLong,
    /// Neither prefix, no closing bracket, or something after it.
    #[error("a push token is ExponentPushToken[…] or ExpoPushToken[…]")]
    NotBracketed,
    #[error("a push token holds at least one character between its brackets")]
    Empty,
    /// A space, a bracket, a control character or a character outside ASCII between the brackets.
    #[error("a push token holds printable ASCII alone between its brackets, no space or bracket")]
    ForbiddenCharacter,
}

impl PushToken {
    /// Reads a token as the app sent it, untrimmed.
    pub fn new(text: &str) -> Result<Self, PushTokenError> {
        if text.chars().count() > MAX_LENGTH {
            return Err(PushTokenError::TooLong);
        }
        let inside = PREFIXES
            .iter()
            .find_map(|prefix| text.strip_prefix(prefix))
            .and_then(|rest| rest.strip_suffix(']'))
            .ok_or(PushTokenError::NotBracketed)?;
        if inside.is_empty() {
            return Err(PushTokenError::Empty);
        }
        if !inside.chars().all(allowed_inside) {
            return Err(PushTokenError::ForbiddenCharacter);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Printable ASCII, which leaves out the space and the controls, without the brackets.
fn allowed_inside(character: char) -> bool {
    character.is_ascii_graphic() && character != '[' && character != ']'
}

impl fmt::Debug for PushToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PushToken(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(text: &str) -> Option<PushTokenError> {
        PushToken::new(text).err()
    }

    /// A token of `length` characters in all, in the first form.
    fn of_length(length: usize) -> String {
        format!("ExponentPushToken[{}]", "x".repeat(length - 19))
    }

    #[test]
    fn both_forms_are_kept_as_sent() {
        for text in [
            "ExponentPushToken[xxxxxxxxxxxxxxxxxxxxxx]",
            "ExpoPushToken[AbC-123_x.y~!@#$%^&*()=+{}|;:',<>/?\"`\\]",
        ] {
            assert_eq!(PushToken::new(text).unwrap().as_str(), text, "{text:?}");
        }
    }

    #[test]
    fn one_character_between_the_brackets_is_enough() {
        assert_eq!(
            PushToken::new("ExpoPushToken[a]").unwrap().as_str(),
            "ExpoPushToken[a]"
        );
    }

    #[test]
    fn a_token_of_two_hundred_characters_is_kept_and_one_more_is_refused() {
        assert_eq!(PushToken::new(&of_length(200)).unwrap().as_str().len(), 200);
        assert_eq!(refusal(&of_length(201)), Some(PushTokenError::TooLong));
    }

    #[test]
    fn the_length_counts_characters_not_bytes() {
        let wide = format!("ExpoPushToken[{}]", "ñ".repeat(150));

        assert_eq!(refusal(&wide), Some(PushTokenError::ForbiddenCharacter));
    }

    #[test]
    fn a_text_outside_both_forms_is_refused() {
        for text in [
            "",
            "ExponentPushToken",
            "ExponentPushToken[",
            "ExponentPushToken[abc",
            "ExponentPushToken[abc]x",
            "ExponentPushToken[abc]\n",
            " ExponentPushToken[abc]",
            "exponentpushtoken[abc]",
            "ExpoPushToken(abc)",
            "FirebasePushToken[abc]",
            "0b3b7e30-3c5b-4a3b-9f1a-6c3c1e2d7f10",
        ] {
            assert_eq!(
                refusal(text),
                Some(PushTokenError::NotBracketed),
                "{text:?}"
            );
        }
    }

    #[test]
    fn nothing_between_the_brackets_is_empty() {
        for text in ["ExponentPushToken[]", "ExpoPushToken[]"] {
            assert_eq!(refusal(text), Some(PushTokenError::Empty), "{text:?}");
        }
    }

    #[test]
    fn a_space_a_bracket_a_control_or_a_wide_character_inside_is_refused() {
        for inside in [
            "a b", "a[b", "a]b", "a\tb", "a\u{7f}b", "a\nb", "añb", "a\u{0}b",
        ] {
            let text = format!("ExponentPushToken[{inside}]");
            assert_eq!(
                refusal(&text),
                Some(PushTokenError::ForbiddenCharacter),
                "{text:?}"
            );
        }
    }

    #[test]
    fn debug_hides_the_token() {
        let token = PushToken::new("ExponentPushToken[secret]").unwrap();

        let shown = format!("{token:?}");

        assert_eq!(shown, "PushToken(******)");
    }

    #[test]
    fn a_refusal_never_quotes_the_text() {
        for text in [
            "Secret".to_owned(),
            "ExpoPushToken[]".to_owned(),
            "ExpoPushToken[Secret Secret]".to_owned(),
            format!("ExpoPushToken[{}]", "Secret".repeat(40)),
        ] {
            let message = refusal(&text).unwrap().to_string();
            assert!(!message.contains("Secret"), "{message}");
            assert!(!message.is_empty());
        }
    }
}
