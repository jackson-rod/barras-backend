//! `TickerEntry`: a pair's figures over 24 hours, as the source's ticker says them (BAR-34 plan
//! R2).

use time::OffsetDateTime;

use super::market_number::{MarketNumber, MarketNumberError, MarketPrice};

/// A pair's line of the ticker. Its fields are public: each holds its own rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickerEntry {
    /// The source's name of the pair, such as `btcusd`.
    pub pair: String,
    pub last: MarketPrice,
    /// The price 24 hours before, by which the change is divided.
    pub open_24h: MarketPrice,
    // 0 or more, not over 0: a pair that traded nothing in 24 hours must keep a quote (R3).
    pub high_24h: MarketNumber,
    pub low_24h: MarketNumber,
    pub volume_24h: MarketNumber,
    /// The average price of the 24 hours, weighted by volume.
    pub vwap_24h: MarketNumber,
    pub at: OffsetDateTime,
}

/// The texts of a line of the ticker, as the source writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickerTexts<'a> {
    pub last: &'a str,
    pub open_24h: &'a str,
    pub high_24h: &'a str,
    pub low_24h: &'a str,
    pub volume_24h: &'a str,
    pub vwap_24h: &'a str,
}

impl TickerEntry {
    /// Reads the source's texts. One number refused refuses the entry whole.
    pub fn read(
        pair: &str,
        texts: TickerTexts<'_>,
        at: OffsetDateTime,
    ) -> Result<Self, MarketNumberError> {
        Ok(Self {
            pair: pair.to_owned(),
            last: MarketPrice::parse(texts.last)?,
            open_24h: MarketPrice::parse(texts.open_24h)?,
            high_24h: MarketNumber::parse(texts.high_24h)?,
            low_24h: MarketNumber::parse(texts.low_24h)?,
            volume_24h: MarketNumber::parse(texts.volume_24h)?,
            vwap_24h: MarketNumber::parse(texts.vwap_24h)?,
            at,
        })
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    const AT: OffsetDateTime = datetime!(2026-12-21 15:00 UTC);

    const TEXTS: TickerTexts<'static> = TickerTexts {
        last: "101",
        open_24h: "100",
        high_24h: "110",
        low_24h: "90",
        volume_24h: "12.50000000",
        vwap_24h: "102",
    };

    fn refused(texts: TickerTexts<'_>) -> Option<MarketNumberError> {
        TickerEntry::read("btcusd", texts, AT).err()
    }

    #[test]
    fn an_entry_keeps_each_figure_in_its_place() {
        let entry = TickerEntry::read("btcusd", TEXTS, AT).unwrap();
        assert_eq!((entry.pair.as_str(), entry.at), ("btcusd", AT));
        let prices = [entry.last, entry.open_24h].map(|price| price.decimal().to_string());
        assert_eq!(prices, ["101", "100"]);
        let figures = [
            entry.high_24h,
            entry.low_24h,
            entry.volume_24h,
            entry.vwap_24h,
        ];
        let figures = figures.map(|figure| figure.decimal().to_string());
        assert_eq!(figures, ["110", "90", "12.5", "102"]);
    }

    #[test]
    fn the_last_price_and_the_open_are_over_zero_and_the_other_figures_may_be_zero() {
        let last = TickerTexts { last: "0", ..TEXTS };
        let open = TickerTexts {
            open_24h: "0.00",
            ..TEXTS
        };
        for texts in [last, open] {
            assert_eq!(refused(texts), Some(MarketNumberError::Zero));
        }
        let quiet = TickerTexts {
            high_24h: "0",
            low_24h: "0",
            volume_24h: "0",
            vwap_24h: "0",
            ..TEXTS
        };
        assert_eq!(refused(quiet), None);
    }

    #[test]
    fn one_figure_refused_refuses_the_entry() {
        for texts in [
            TickerTexts { last: "", ..TEXTS },
            TickerTexts {
                open_24h: "",
                ..TEXTS
            },
            TickerTexts {
                high_24h: "",
                ..TEXTS
            },
            TickerTexts {
                low_24h: "",
                ..TEXTS
            },
            TickerTexts {
                volume_24h: "",
                ..TEXTS
            },
            TickerTexts {
                vwap_24h: "",
                ..TEXTS
            },
        ] {
            assert_eq!(refused(texts), Some(MarketNumberError::NotADecimal));
        }
    }
}
