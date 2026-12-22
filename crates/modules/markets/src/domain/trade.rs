//! `Trade`: one trade, as the source's stream says it (BAR-34 plan R1).

use time::OffsetDateTime;

use super::market_number::{MarketNumber, MarketNumberError, MarketPrice};

/// A trade of a pair. Its fields are public: each holds its own rule, and no rule binds two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    /// The source's name of what traded, such as `btcusd`.
    pub pair: String,
    pub price: MarketPrice,
    /// In the base, such as bitcoins.
    pub amount: MarketNumber,
    pub at: OffsetDateTime,
}

impl Trade {
    /// Reads the source's texts. One whose number is refused is no trade.
    pub fn read(
        pair: &str,
        price: &str,
        amount: &str,
        at: OffsetDateTime,
    ) -> Result<Self, MarketNumberError> {
        Ok(Self {
            pair: pair.to_owned(),
            price: MarketPrice::parse(price)?,
            amount: MarketNumber::parse(amount)?,
            at,
        })
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    const AT: OffsetDateTime = datetime!(2026-12-21 15:00 UTC);

    #[test]
    fn a_trade_keeps_what_the_source_said() {
        let trade = Trade::read("btcusd", "64250.50", "0.01000000", AT).unwrap();
        assert_eq!((trade.pair.as_str(), trade.at), ("btcusd", AT));
        assert_eq!(trade.price.decimal().to_string(), "64250.5");
        assert_eq!(trade.amount.decimal().to_string(), "0.01");
    }

    #[test]
    fn a_trade_whose_number_is_refused_says_which_rule_it_broke() {
        let refused = |price, amount| Trade::read("btcusd", price, amount, AT).unwrap_err();
        assert_eq!(refused("0", "1"), MarketNumberError::Zero);
        assert_eq!(refused("1", "-1"), MarketNumberError::NotADecimal);
    }
}
