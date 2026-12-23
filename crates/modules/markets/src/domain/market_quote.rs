//! `MarketQuote`: what a person reads of an instrument's price (BAR-32 spec §3.7; BAR-34 plan
//! R2, S2).

use barras_kernel::{InstrumentId, round_money};
use time::{Duration, OffsetDateTime};

use super::bar::DayClose;
use super::market_change::MarketChange;
use super::market_number::{MarketNumber, MarketNumberError, MarketPrice};

/// An instrument's price, and its figures over 24 hours. Its currency is its instrument's. Its
/// fields are public: each holds its own rule, and `QuoteBook` is what makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketQuote {
    pub instrument: InstrumentId,
    pub price: MarketPrice,
    pub change_24h: MarketChange,
    pub high_24h: MarketNumber,
    pub low_24h: MarketNumber,
    /// In the base, such as bitcoins.
    pub volume_24h: MarketNumber,
    /// In the instrument's currency, at 2 places at most.
    pub quote_volume_24h: MarketNumber,
    /// When the source last vouched for the figures.
    pub at: OffsetDateTime,
}

/// How long after its time a quote is in force, and a bar closes the days after its own.
pub(super) const IN_FORCE_FOR: Duration = Duration::days(7);

impl MarketQuote {
    /// Whether the quote is in force: its time is less than 7 days before `now` (BAR-36 plan R7).
    pub fn in_force_at(&self, now: OffsetDateTime) -> bool {
        self.at > Self::in_force_after(now)
    }

    /// The time after which a quote is still in force at `now`, for a store to compare with.
    pub fn in_force_after(now: OffsetDateTime) -> OffsetDateTime {
        now - IN_FORCE_FOR
    }

    /// What a volume traded in the currency: the volume times its average price weighted by
    /// volume. It is money, so `round_money` rounds it.
    pub fn quote_volume(
        volume: MarketNumber,
        vwap: MarketNumber,
    ) -> Result<MarketNumber, MarketNumberError> {
        let traded = volume
            .decimal()
            .checked_mul(vwap.decimal())
            .ok_or(MarketNumberError::OutOfBounds)?;
        MarketNumber::new(round_money(traded))
    }

    /// Whether the other quote says the same but for its time.
    pub fn has_the_figures_of(&self, other: &Self) -> bool {
        Self {
            at: other.at,
            ..*self
        } == *other
    }
}

/// The price of a quote in force, and its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceInForce {
    pub price: MarketPrice,
    pub at: OffsetDateTime,
}

/// What an instrument is worth now and was worth at the end of past days: what capital values an
/// investment with (ADR-0049).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentPrices {
    pub instrument: InstrumentId,
    /// The code of the source that prices it, such as `bitstamp`; none when none does.
    pub source: Option<String>,
    /// None without a quote in force.
    pub in_force: Option<PriceInForce>,
    /// One for each day asked for that has an hourly bar, in any order.
    pub closes: Vec<DayClose>,
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::testing::sample_quote;

    fn number(text: &str) -> MarketNumber {
        MarketNumber::parse(text).unwrap()
    }

    fn quote_volume(volume: &str, vwap: &str) -> Result<MarketNumber, MarketNumberError> {
        MarketQuote::quote_volume(number(volume), number(vwap))
    }

    #[test]
    fn the_quote_volume_is_the_volume_times_its_average_price_rounded_as_money() {
        for (volume, vwap, traded) in [
            ("1234.5", "64000.25", "79008308.63"),
            ("0.5", "0.01", "0.01"),
            ("0.5", "0.0099", "0"),
            ("0", "0", "0"),
        ] {
            assert_eq!(quote_volume(volume, vwap), Ok(number(traded)), "{volume}");
        }
    }

    #[test]
    fn a_quote_volume_at_the_limit_is_held_and_one_past_it_refused() {
        // The product has 36 digits, more than a decimal holds, and is under 10^18.
        let fine = "0.999999999999999999";
        let held = quote_volume("999999999999999998", fine);
        assert_eq!(held, Ok(number("999999999999999997")));
        assert_eq!(
            quote_volume("99999999999999999.999", "10"),
            Ok(number("999999999999999999.99"))
        );
        // The first rounds up to 10^18; the last is past what a decimal holds at all.
        for (volume, vwap) in [
            ("99999999999999999.9995", "10"),
            ("1000000000", "1000000000"),
            ("999999999999999999", "999999999999999999"),
        ] {
            let refused = quote_volume(volume, vwap);
            assert_eq!(refused, Err(MarketNumberError::OutOfBounds), "{volume}");
        }
    }

    #[test]
    fn a_quote_is_in_force_until_7_days_after_its_time() {
        let at = datetime!(2026-12-21 15:00 UTC);
        let quote = sample_quote(InstrumentId::generate(), 5, at);
        let week = Duration::days(7);
        assert!(quote.in_force_at(at));
        assert!(quote.in_force_at(at + week - Duration::NANOSECOND));
        assert!(!quote.in_force_at(at + week));
    }

    #[test]
    fn two_quotes_have_the_same_figures_when_only_their_time_differs() {
        let quote = MarketQuote {
            instrument: InstrumentId::generate(),
            price: MarketPrice::parse("5").unwrap(),
            change_24h: MarketChange::new(1.into()).unwrap(),
            high_24h: number("6"),
            low_24h: number("4"),
            volume_24h: number("10"),
            quote_volume_24h: number("50"),
            at: datetime!(2026-12-21 15:00 UTC),
        };
        let later = MarketQuote {
            at: quote.at + Duration::SECOND,
            ..quote
        };
        assert!(quote.has_the_figures_of(&later));
        let traded = MarketQuote {
            volume_24h: number("11"),
            ..later
        };
        assert!(!quote.has_the_figures_of(&traded));
    }
}
