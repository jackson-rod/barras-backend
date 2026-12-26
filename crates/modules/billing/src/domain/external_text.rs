//! The ids and codes RevenueCat gives, kept as it writes them.

use thiserror::Error;

/// The most characters one has.
const MAX_LENGTH: usize = 255;

/// Why a text of RevenueCat's is not taken. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("expected 1 to 255 printable ASCII characters, no space")]
pub struct ExternalTextError;

fn external_text(text: &str) -> Result<String, ExternalTextError> {
    let allowed = (1..=MAX_LENGTH).contains(&text.len())
        && text.chars().all(|character| character.is_ascii_graphic());
    allowed.then(|| text.to_owned()).ok_or(ExternalTextError)
}

macro_rules! define_external_text {
    ($(#[$attribute:meta])* $name:ident) => {
        $(#[$attribute])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            pub fn parse(text: &str) -> Result<Self, ExternalTextError> {
                external_text(text).map(Self)
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

define_external_text!(
    /// RevenueCat's id of a subscription. A transfer moves it to another person, so for a moment
    /// two people may hold it: it is unique within a person alone.
    SubscriptionId
);

define_external_text!(
    /// RevenueCat's id of a notice, the same each time it sends that notice again.
    NoticeId
);

define_external_text!(
    /// The type of a notice. RevenueCat adds some, so any is taken.
    NoticeKind
);

impl NoticeKind {
    /// Whether it is the one RevenueCat's dashboard sends to try the webhook.
    pub fn is_test(&self) -> bool {
        self.0 == "TEST"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_of_1_to_255_printable_characters_is_kept_as_it_is() {
        for text in ["a", "sub1a2b3c4d5e", &"x".repeat(255)] {
            assert_eq!(SubscriptionId::parse(text).unwrap().as_str(), text);
            assert_eq!(NoticeId::parse(text).unwrap().as_str(), text);
            assert_eq!(NoticeKind::parse(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn an_empty_a_long_and_an_unprintable_text_are_refused() {
        for text in ["", &"x".repeat(256), "a b", "a\n", "añ"] {
            assert_eq!(NoticeId::parse(text), Err(ExternalTextError), "{text:?}");
        }
    }

    #[test]
    fn only_the_type_test_is_a_test() {
        assert!(NoticeKind::parse("TEST").unwrap().is_test());
        assert!(!NoticeKind::parse("RENEWAL").unwrap().is_test());
    }
}
