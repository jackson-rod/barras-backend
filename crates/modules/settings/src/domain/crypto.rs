//! `Crypto`: the cryptos a person holds, onboarding's step 2 (BAR-96 spec §3.6).

use barras_kernel::fixed_code::FixedCode;

/// A crypto a person holds. `Other` stands for any crypto the list lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Crypto {
    Btc,
    Eth,
    Usdt,
    Usdc,
    Sol,
    Other,
}

impl Crypto {
    /// The ticker, a proper name no language changes, which the server serves beside the
    /// code. `Other` has none: the app writes its word.
    pub fn ticker(self) -> Option<&'static str> {
        match self {
            Self::Btc => Some("BTC"),
            Self::Eth => Some("ETH"),
            Self::Usdt => Some("USDT"),
            Self::Usdc => Some("USDC"),
            Self::Sol => Some("SOL"),
            Self::Other => None,
        }
    }
}

impl FixedCode for Crypto {
    const ALL: &'static [Self] = &[
        Self::Btc,
        Self::Eth,
        Self::Usdt,
        Self::Usdc,
        Self::Sol,
        Self::Other,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Btc => "btc",
            Self::Eth => "eth",
            Self::Usdt => "usdt",
            Self::Usdc => "usdc",
            Self::Sol => "sol",
            Self::Other => "other",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<Crypto>(&["btc", "eth", "usdt", "usdc", "sol", "other"], "xrp");
    }

    #[test]
    fn each_crypto_but_other_has_its_ticker() {
        let tickers: Vec<_> = Crypto::ALL.iter().map(|crypto| crypto.ticker()).collect();
        assert_eq!(
            tickers,
            [
                Some("BTC"),
                Some("ETH"),
                Some("USDT"),
                Some("USDC"),
                Some("SOL"),
                None
            ]
        );
    }
}
