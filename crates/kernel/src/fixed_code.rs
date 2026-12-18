//! The fixed codes of the lists a person picks from (ADR-0042; BAR-96 spec §3.6).

use thiserror::Error;

#[cfg(any(test, feature = "testing"))]
pub use check::assert_catalog;

/// A catalog of fixed codes: an enum whose items the app shows in the order of `ALL`. A code
/// is public API: it is never renamed, never given to another item and never deleted. An item
/// Barras stops offering is retired, and stays in `ALL` so that an answer that holds it reads.
pub trait FixedCode: Copy + 'static {
    /// Every item, retired ones included, in the order the app shows them.
    const ALL: &'static [Self];

    /// The item's code: 1 to 32 characters of `a-z 0-9 _`, the first a letter.
    fn code(self) -> &'static str;

    /// Whether Barras has stopped offering the item. No code is retired yet, so a catalog
    /// overrides this only when it retires one.
    fn retired(self) -> bool {
        false
    }
}

/// Why a code was refused. It names the rule broken, never the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CodeError {
    #[error("the code is not in its catalog")]
    Unknown,
    #[error("the code is retired")]
    Retired,
}

/// Reads any code of the catalog, a retired one included, as a stored answer is read.
pub fn read<T: FixedCode>(code: &str) -> Result<T, CodeError> {
    T::ALL
        .iter()
        .copied()
        .find(|item| item.code() == code)
        .ok_or(CodeError::Unknown)
}

/// Reads a code that a person may pick now, as a save does: a retired one is refused too.
pub fn choose<T: FixedCode>(code: &str) -> Result<T, CodeError> {
    let item = read::<T>(code)?;
    if item.retired() {
        return Err(CodeError::Retired);
    }
    Ok(item)
}

/// The items a person may pick now, in the catalog's order, as the lists route serves them.
pub fn offered<T: FixedCode>() -> Vec<T> {
    T::ALL
        .iter()
        .copied()
        .filter(|item| !item.retired())
        .collect()
}

#[cfg(any(test, feature = "testing"))]
mod check {
    use std::fmt::Debug;

    use super::{CodeError, FixedCode, choose, offered, read};

    /// Holds a product catalog to the codes its test writes out, in order: so a code renamed
    /// or moved fails the test. Each code reads back as its item, none is retired, and
    /// `outside` is refused.
    pub fn assert_catalog<T: FixedCode + PartialEq + Debug>(codes: &[&str], outside: &str) {
        let written: Vec<&str> = T::ALL.iter().map(|item| item.code()).collect();
        assert_eq!(written, codes);
        for &item in T::ALL {
            assert!(is_a_code(item.code()), "{} breaks the rule", item.code());
            assert_eq!(read::<T>(item.code()), Ok(item));
            assert_eq!(choose::<T>(item.code()), Ok(item));
        }
        assert_eq!(offered::<T>(), T::ALL);
        assert_eq!(read::<T>(outside), Err(CodeError::Unknown));
    }

    // The rule of ADR-0042, written once here so that every catalog's test holds it.
    pub(super) fn is_a_code(code: &str) -> bool {
        let mut characters = code.chars();
        characters
            .next()
            .is_some_and(|first| first.is_ascii_lowercase())
            && code.len() <= 32
            && characters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    }
}

#[cfg(test)]
mod tests {
    use super::check::is_a_code;
    use super::*;

    /// A catalog of the tests alone, since no product catalog retires a code yet (BAR-19
    /// plan R6).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fruit {
        Apple,
        Pear,
        Quince,
    }

    impl FixedCode for Fruit {
        const ALL: &'static [Self] = &[Self::Apple, Self::Pear, Self::Quince];

        fn code(self) -> &'static str {
            match self {
                Self::Apple => "apple",
                Self::Pear => "pear",
                Self::Quince => "quince",
            }
        }

        fn retired(self) -> bool {
            self == Self::Pear
        }
    }

    #[test]
    fn a_retired_code_still_reads() {
        assert_eq!(read::<Fruit>("apple"), Ok(Fruit::Apple));
        assert_eq!(read::<Fruit>("pear"), Ok(Fruit::Pear));
    }

    #[test]
    fn a_retired_code_is_refused_on_a_save() {
        assert_eq!(choose::<Fruit>("quince"), Ok(Fruit::Quince));
        assert_eq!(choose::<Fruit>("pear"), Err(CodeError::Retired));
    }

    #[test]
    fn a_code_outside_the_catalog_is_unknown_to_both() {
        for code in ["plum", "Apple", "apple ", ""] {
            assert_eq!(read::<Fruit>(code), Err(CodeError::Unknown), "{code:?}");
            assert_eq!(choose::<Fruit>(code), Err(CodeError::Unknown), "{code:?}");
        }
    }

    #[test]
    fn the_offered_codes_leave_out_the_retired_one_in_order() {
        assert_eq!(offered::<Fruit>(), [Fruit::Apple, Fruit::Quince]);
    }

    #[test]
    fn the_rule_of_a_code() {
        for code in ["a", "btc", "neobank_or_wallet", "a1_b2", &"a".repeat(32)] {
            assert!(is_a_code(code), "{code:?}");
        }
        for code in ["", "1a", "_a", "Btc", "b-tc", "b tc", "ñ", &"a".repeat(33)] {
            assert!(!is_a_code(code), "{code:?}");
        }
    }

    #[test]
    fn each_refusal_has_a_message() {
        for error in [CodeError::Unknown, CodeError::Retired] {
            assert!(!error.to_string().is_empty());
        }
    }
}
