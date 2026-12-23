//! `Bar`: what an instrument's price did in an interval (BAR-32 spec §3.6; BAR-34 plan S1, S2).

use barras_kernel::{Currency, InstrumentId};
use thiserror::Error;
use time::{Date, OffsetDateTime};

use super::bar_interval::BarInterval;
use super::market_number::{MarketNumber, MarketNumberError, MarketPrice};

/// Why numbers make no bar. It names the rule broken, never a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BarError {
    #[error("a bar's open and close are between its low and its high")]
    OutsideItsRange,
    #[error(transparent)]
    Number(#[from] MarketNumberError),
}

/// The five numbers of a bar, not yet held to each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarFigures {
    pub open: MarketPrice,
    pub high: MarketPrice,
    pub low: MarketPrice,
    pub close: MarketPrice,
    /// In the base, such as bitcoins.
    pub volume: MarketNumber,
}

/// A bar whose open and close are between its low and its high.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bar {
    interval: BarInterval,
    starts_at: OffsetDateTime,
    figures: BarFigures,
}

impl Bar {
    pub fn new(
        interval: BarInterval,
        starts_at: OffsetDateTime,
        figures: BarFigures,
    ) -> Result<Self, BarError> {
        let range = figures.low..=figures.high;
        if !range.contains(&figures.open) || !range.contains(&figures.close) {
            return Err(BarError::OutsideItsRange);
        }
        Ok(Self {
            interval,
            starts_at,
            figures,
        })
    }

    pub fn interval(&self) -> BarInterval {
        self.interval
    }

    pub fn starts_at(&self) -> OffsetDateTime {
        self.starts_at
    }

    pub fn figures(&self) -> BarFigures {
        self.figures
    }
}

/// A bar, and the instrument whose price it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstrumentBar {
    pub instrument: InstrumentId,
    pub bar: Bar,
}

/// An instrument's bars of an interval, the oldest first: what a chart draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarSeries {
    /// The instrument's, in which the prices are.
    pub currency: Currency,
    pub interval: BarInterval,
    pub bars: Vec<Bar>,
}

/// What an instrument closed a day of Bogotá at: the close of its last bar that starts within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayClose {
    pub day: Date,
    pub close: MarketPrice,
}

/// What an instrument closed at, on the day that was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstrumentClose {
    pub instrument: InstrumentId,
    pub close: MarketPrice,
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    const START: OffsetDateTime = datetime!(2026-12-21 15:00 UTC);

    /// The open, high, low and close of a bar.
    fn figures([open, high, low, close]: [&str; 4]) -> BarFigures {
        let price = |text| MarketPrice::parse(text).unwrap();
        BarFigures {
            open: price(open),
            high: price(high),
            low: price(low),
            close: price(close),
            volume: MarketNumber::parse("0").unwrap(),
        }
    }

    #[test]
    fn a_bar_holds_its_open_and_its_close_within_its_range_ends_included() {
        for prices in [
            ["2", "3", "1", "2"],
            ["1", "3", "1", "3"],
            ["3", "3", "1", "1"],
            ["2", "2", "2", "2"],
        ] {
            let bar = Bar::new(BarInterval::Hour, START, figures(prices)).unwrap();
            assert_eq!(
                (bar.interval(), bar.starts_at()),
                (BarInterval::Hour, START)
            );
            assert_eq!(bar.figures(), figures(prices));
        }
    }

    #[test]
    fn an_open_or_a_close_outside_the_range_makes_no_bar() {
        for prices in [
            ["0.9", "3", "1", "2"],
            ["3.1", "3", "1", "2"],
            ["2", "3", "1", "0.9"],
            ["2", "3", "1", "3.1"],
            ["2", "1", "3", "2"],
        ] {
            let bar = Bar::new(BarInterval::Hour, START, figures(prices));
            assert_eq!(bar, Err(BarError::OutsideItsRange), "{prices:?}");
        }
    }
}
