//! `AssetClass`: what an investment is (BAR-22 spec §3.5).

use barras_kernel::fixed_code::FixedCode;

/// What an investment is: crypto, stocks or a bank product. It decides the kinds of movement the
/// investment takes (`MovementKind::takes`), and is fixed once the investment is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssetClass {
    Crypto,
    Stocks,
    Bank,
}

impl FixedCode for AssetClass {
    const ALL: &'static [Self] = &[Self::Crypto, Self::Stocks, Self::Bank];

    fn code(self) -> &'static str {
        match self {
            Self::Crypto => "crypto",
            Self::Stocks => "stocks",
            Self::Bank => "bank",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<AssetClass>(&["crypto", "stocks", "bank"], "cash");
    }
}
