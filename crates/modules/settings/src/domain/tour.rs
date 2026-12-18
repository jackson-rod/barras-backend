//! `Tour`: the first-visit tours a person has seen (BAR-96 spec §3.6, §3.7).

use barras_kernel::fixed_code::FixedCode;

/// A first-visit tour, one per section of the app, in the wireframe's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tour {
    Home,
    Markets,
    Indicators,
    News,
    Capital,
    Goals,
}

impl FixedCode for Tour {
    const ALL: &'static [Self] = &[
        Self::Home,
        Self::Markets,
        Self::Indicators,
        Self::News,
        Self::Capital,
        Self::Goals,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Markets => "markets",
            Self::Indicators => "indicators",
            Self::News => "news",
            Self::Capital => "capital",
            Self::Goals => "goals",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<Tour>(
            &["home", "markets", "indicators", "news", "capital", "goals"],
            "trends",
        );
    }
}
