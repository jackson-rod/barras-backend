//! `OnboardingCode`: the code of onboarding's crypto that names an instrument (BAR-36 plan R9).

use thiserror::Error;

/// Why a text is not the code of a crypto. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a crypto's code is 1 to 32 characters of a-z and 0-9")]
pub struct OnboardingCodeError;

/// The code by which onboarding names an instrument's crypto, as `btc`. Its form alone is held
/// here: which codes there are is settings' to say, and the catalog's CHECK holds them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OnboardingCode(String);

impl OnboardingCode {
    pub const MAX_LENGTH: usize = 32;

    pub fn new(text: &str) -> Result<Self, OnboardingCodeError> {
        let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
        let fits = (1..=Self::MAX_LENGTH).contains(&text.len());
        if !fits || !text.bytes().all(allowed) {
            return Err(OnboardingCodeError);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_1_to_32_lower_case_letters_and_digits() {
        let longest = "9".repeat(32);
        for text in ["btc", "usdt", "a", longest.as_str()] {
            let code = OnboardingCode::new(text).map(|code| code.as_str().to_owned());
            assert_eq!(code, Ok(text.to_owned()));
        }
    }

    #[test]
    fn any_other_text_is_refused() {
        let long = "a".repeat(33);
        for text in ["", long.as_str(), "BTC", "b tc", "btc-usd", "ñu"] {
            assert_eq!(
                OnboardingCode::new(text),
                Err(OnboardingCodeError),
                "{text:?}"
            );
        }
    }
}
