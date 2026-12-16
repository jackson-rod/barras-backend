//! `Language`: the language a person sets in the menu (BAR-96 spec §3.6, §3.7).

use super::fixed_code::FixedCode;

/// A language the app speaks. A person who sets none follows the phone's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Es,
    En,
}

impl FixedCode for Language {
    const ALL: &'static [Self] = &[Self::Es, Self::En];

    fn code(self) -> &'static str {
        match self {
            Self::Es => "es",
            Self::En => "en",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::fixed_code::tests::assert_catalog;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<Language>(&["es", "en"], "pt");
    }
}
