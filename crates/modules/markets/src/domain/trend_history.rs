//! `TrendRange` and `TrendHistory`: an instrument's past places in the ranking of the trends
//! (BAR-56 plan R7).

use std::ops::Range;

use barras_kernel::fixed_code::FixedCode;
use time::{Duration, OffsetDateTime};

use super::bar_interval::BarInterval;

/// How far back a history of the trends goes from now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrendRange {
    /// The last 7 days, by hours.
    Week,
    /// The last 30 days, by hours.
    Month,
    /// The last 366 days, by days of Bogotá.
    Year,
}

impl TrendRange {
    /// How long each point stands for, and the starts of those the range holds.
    pub fn points(self, now: OffsetDateTime) -> (BarInterval, Range<OffsetDateTime>) {
        let (interval, window) = match self {
            Self::Week => (BarInterval::Hour, Duration::WEEK),
            Self::Month => (BarInterval::Hour, Duration::days(30)),
            Self::Year => (BarInterval::Day, Duration::days(366)),
        };
        (interval, interval.starts_within(window, now))
    }
}

impl FixedCode for TrendRange {
    const ALL: &'static [Self] = &[Self::Week, Self::Month, Self::Year];

    fn code(self) -> &'static str {
        match self {
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

/// Where an instrument was in the ranking over an hour or a day: its best place, the lowest number,
/// and its score in that place, the highest when it held the place more than once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrendPoint {
    pub starts_at: OffsetDateTime,
    pub rank: u32,
    pub score: u8,
}

/// An instrument's points, the oldest first. An hour or a day in which it was not ranked has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrendHistory {
    pub interval: BarInterval,
    pub points: Vec<TrendPoint>,
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;
    use time::macros::datetime;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<TrendRange>(&["week", "month", "year"], "day");
    }

    #[test]
    fn each_range_has_its_interval_and_its_most_points() {
        let now = datetime!(2026-12-22 15:07:30 UTC);
        for (range, interval, most, end) in [
            (
                TrendRange::Week,
                BarInterval::Hour,
                168,
                datetime!(2026-12-22 16:00 UTC),
            ),
            (
                TrendRange::Month,
                BarInterval::Hour,
                720,
                datetime!(2026-12-22 16:00 UTC),
            ),
            (
                TrendRange::Year,
                BarInterval::Day,
                366,
                datetime!(2026-12-23 05:00 UTC),
            ),
        ] {
            let start = end - interval.duration() * most;
            assert_eq!(range.points(now), (interval, start..end));
        }
    }
}
