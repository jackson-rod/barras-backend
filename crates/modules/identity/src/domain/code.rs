//! `Code`: the code an email carries to prove its address (BAR-14 spec §3.2).

use std::fmt;

use thiserror::Error;
use time::Duration;

/// Six ASCII digits. `Debug` hides them, so that no log shows a code.
#[derive(Clone, PartialEq, Eq)]
pub struct Code(String);

/// A text that is not six ASCII digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a code is six ASCII digits")]
pub struct NotACode;

/// How many guesses an address may make: the attempts each code allows, and the wrong guesses
/// across its codes in each window, the windows counted from the Unix epoch (BAR-15 plan, R28).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guesses {
    /// The attempts a code allows, the right one included.
    pub per_code: u32,
    /// The wrong guesses an address may make in one window; past them its verifies wait for
    /// the next.
    pub wrong_per_window: u32,
    pub window: Duration,
}

impl Code {
    /// How long a code lives once sent.
    pub const LIFETIME: Duration = Duration::minutes(10);

    /// The guesses an address may make (BAR-14 spec §3.2).
    pub const GUESSES: Guesses = Guesses {
        per_code: 5,
        wrong_per_window: 10,
        window: Duration::DAY,
    };

    /// Reads six ASCII digits, as they are: nothing is trimmed.
    pub fn parse(text: &str) -> Result<Self, NotACode> {
        if text.len() == 6 && text.bytes().all(|byte| byte.is_ascii_digit()) {
            Ok(Self(text.to_owned()))
        } else {
            Err(NotACode)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Code(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_ascii_digits_are_a_code_and_keep_their_leading_zero() {
        assert_eq!(Code::parse("012345").unwrap().as_str(), "012345");
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            "12345",
            "1234567",
            "12345a",
            "١٢٣٤٥٦",
            " 123456",
            "123 456",
        ] {
            assert_eq!(Code::parse(text), Err(NotACode), "{text:?}");
        }
    }

    #[test]
    fn debug_hides_the_digits() {
        assert_eq!(
            format!("{:?}", Code::parse("012345").unwrap()),
            "Code(******)"
        );
    }
}
