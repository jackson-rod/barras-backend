//! `BarRange`: how far back a chart goes (BAR-32 spec §3.8; BAR-36 plan R4).

use barras_kernel::Feature;
use barras_kernel::fixed_code::FixedCode;
use time::{Duration, OffsetDateTime};

use super::bar_interval::BarInterval;

/// How far back a chart goes from now: a window of time, not a period of the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarRange {
    /// The last 24 hours, by minutes.
    Day,
    /// The last 7 days, by hours.
    Week,
    /// The last 30 days, by hours.
    Month,
    /// The last 366 days, by days of Bogotá.
    Year,
}

impl BarRange {
    /// How long each of its bars lasts.
    pub fn interval(self) -> BarInterval {
        match self {
            Self::Day => BarInterval::Minute,
            Self::Week | Self::Month => BarInterval::Hour,
            Self::Year => BarInterval::Day,
        }
    }

    /// The time its bars start after. The time itself is left out, so that a range never holds a
    /// bar more than the window has intervals.
    pub fn starts_after(self, now: OffsetDateTime) -> OffsetDateTime {
        now - self.window()
    }

    /// The feature a plan needs to see it; none when every plan does.
    pub fn feature(self) -> Option<Feature> {
        match self {
            Self::Day | Self::Week => None,
            Self::Month | Self::Year => Some(Feature::FullHistory),
        }
    }

    fn window(self) -> Duration {
        match self {
            Self::Day => Duration::DAY,
            Self::Week => Duration::WEEK,
            Self::Month => Duration::days(30),
            Self::Year => Duration::days(366),
        }
    }
}

impl FixedCode for BarRange {
    const ALL: &'static [Self] = &[Self::Day, Self::Week, Self::Month, Self::Year];

    fn code(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;
    use time::macros::datetime;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<BarRange>(&["day", "week", "month", "year"], "decade");
    }

    #[test]
    fn each_range_has_its_interval_and_its_most_bars() {
        // One on a bar's start and one within a bar: neither holds a bar more.
        for now in [
            datetime!(2026-12-22 05:00 UTC),
            datetime!(2026-12-22 15:07:30 UTC),
        ] {
            for (range, interval, most) in [
                (BarRange::Day, BarInterval::Minute, 1_440),
                (BarRange::Week, BarInterval::Hour, 168),
                (BarRange::Month, BarInterval::Hour, 720),
                (BarRange::Year, BarInterval::Day, 366),
            ] {
                assert_eq!(range.interval(), interval);
                let after = range.starts_after(now);
                let mut start = match interval {
                    BarInterval::Minute => now.truncate_to_minute(),
                    BarInterval::Hour | BarInterval::Day => interval.newest_start(now),
                };
                let mut bars = 0;
                while start > after {
                    bars += 1;
                    start -= interval.duration();
                }
                assert_eq!(bars, most, "{range:?} at {now}");
            }
        }
    }

    #[test]
    fn the_month_and_the_year_need_the_full_history() {
        let features = BarRange::ALL.iter().map(|range| range.feature());
        let full = Some(Feature::FullHistory);
        assert_eq!(features.collect::<Vec<_>>(), [None, None, full, full]);
    }
}
