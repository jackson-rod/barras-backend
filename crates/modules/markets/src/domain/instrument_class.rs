//! `InstrumentClass`: the market of an instrument, crypto or stocks (BAR-32 spec §3.3).

use barras_kernel::fixed_code::FixedCode;

/// The market of an instrument: a crypto of Bitstamp's dollar pairs, or a share of the COLCAP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InstrumentClass {
    Crypto,
    Stocks,
}

impl FixedCode for InstrumentClass {
    const ALL: &'static [Self] = &[Self::Crypto, Self::Stocks];

    fn code(self) -> &'static str {
        match self {
            Self::Crypto => "crypto",
            Self::Stocks => "stocks",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<InstrumentClass>(&["crypto", "stocks"], "bank");
    }
}
