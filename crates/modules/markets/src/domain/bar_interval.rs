//! `BarInterval`: how long a bar lasts (BAR-32 spec §3.6; BAR-34 plan S1).

use std::ops::Range;

use barras_kernel::{bogota_date, bogota_midnight};
use thiserror::Error;
use time::{Duration, OffsetDateTime};

/// The first day that is filled, 2011-08-01 at 05:00 UTC, from the epoch.
const FIRST_DAY: Duration = Duration::seconds(1_312_174_800);

/// A text that is no interval's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a bar's interval is 1m, 1h or 1d")]
pub struct BarIntervalError;

/// How long a bar lasts. Its codes start with a digit, so it is no `FixedCode` of the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BarInterval {
    Minute,
    Hour,
    /// A day of Bogotá, which starts at 05:00 UTC.
    Day,
}

impl BarInterval {
    pub const ALL: [Self; 3] = [Self::Minute, Self::Hour, Self::Day];

    pub fn code(self) -> &'static str {
        match self {
            Self::Minute => "1m",
            Self::Hour => "1h",
            Self::Day => "1d",
        }
    }

    pub fn parse(code: &str) -> Result<Self, BarIntervalError> {
        Self::ALL
            .into_iter()
            .find(|interval| interval.code() == code)
            .ok_or(BarIntervalError)
    }

    pub fn duration(self) -> Duration {
        match self {
            Self::Minute => Duration::MINUTE,
            Self::Hour => Duration::HOUR,
            Self::Day => Duration::DAY,
        }
    }

    /// How long a bar is kept after its start; none when it is kept always.
    pub fn kept_for(self) -> Option<Duration> {
        match self {
            Self::Minute => Some(Duration::days(30)),
            Self::Hour => Some(Duration::days(2 * 365)),
            Self::Day => None,
        }
    }

    /// How many of the newest bars the regular writes write again each time, so that one read
    /// before it was whole, or missed once, is mended (R4, R5).
    pub fn rewritten(self) -> u32 {
        match self {
            Self::Minute | Self::Hour => 3,
            Self::Day => 2,
        }
    }

    /// How long after a hole's end the hole is still mended: one the source has too is then left
    /// alone, rather than read again for ever (R6).
    pub fn mended_for(self) -> Duration {
        match self {
            Self::Minute | Self::Hour => Duration::days(2),
            Self::Day => Duration::days(7),
        }
    }

    /// When the oldest bar the regular writes still write again starts.
    pub fn oldest_rewritten(self, now: OffsetDateTime) -> OffsetDateTime {
        self.newest_start(now) - self.duration() * (self.rewritten() - 1)
    }

    /// When the oldest bar that is kept starts: the prune deletes those before it, and none of
    /// them is read again. None when every bar is kept.
    pub fn oldest_kept(self, now: OffsetDateTime) -> Option<OffsetDateTime> {
        self.kept_for()
            .map(|window| self.newest_start(now) - window)
    }

    /// When the oldest bar the first fill brings starts, however old the pair is: the 1,000th
    /// minute back, the oldest hour that is kept, and the first of August of 2011 in Bogotá, some
    /// days before the source's first bar (BAR-56 plan R4).
    pub fn filled_from(self, now: OffsetDateTime) -> OffsetDateTime {
        let newest = self.newest_start(now);
        match self {
            Self::Minute => newest - Duration::MINUTE * 999,
            Self::Hour => self.oldest_kept(now).unwrap_or(newest),
            Self::Day => OffsetDateTime::UNIX_EPOCH + FIRST_DAY,
        }
    }

    /// The starts of the bars of the last `window`, the one under way included: never one more than
    /// the window has intervals.
    pub fn starts_within(self, window: Duration, now: OffsetDateTime) -> Range<OffsetDateTime> {
        self.first_start_after(now - window)..self.first_start_after(now)
    }

    fn first_start_after(self, at: OffsetDateTime) -> OffsetDateTime {
        let started = match self {
            Self::Minute => at.truncate_to_minute(),
            Self::Hour => at.truncate_to_hour(),
            Self::Day => bogota_midnight(bogota_date(at)),
        };
        started + self.duration()
    }

    /// When the newest bar that is stored at an instant starts. A minute is stored once closed;
    /// the hour and the day under way hold what they have so far.
    pub fn newest_start(self, now: OffsetDateTime) -> OffsetDateTime {
        match self {
            Self::Minute => now.truncate_to_minute() - Duration::MINUTE,
            Self::Hour => now.truncate_to_hour(),
            Self::Day => bogota_midnight(bogota_date(now)),
        }
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn each_interval_has_its_code_its_length_and_its_window() {
        let facts = BarInterval::ALL.map(|interval| {
            (
                interval.code(),
                interval.duration().whole_seconds(),
                interval.kept_for().map(Duration::whole_days),
                interval.rewritten(),
                interval.mended_for().whole_days(),
            )
        });
        assert_eq!(
            facts,
            [
                ("1m", 60, Some(30), 3, 2),
                ("1h", 3_600, Some(730), 3, 2),
                ("1d", 86_400, None, 2, 7)
            ]
        );
    }

    #[test]
    fn a_code_reads_back_as_its_interval_and_another_text_is_refused() {
        for interval in BarInterval::ALL {
            assert_eq!(BarInterval::parse(interval.code()), Ok(interval));
        }
        for text in ["", "1M", "5m", "1h "] {
            assert_eq!(BarInterval::parse(text), Err(BarIntervalError), "{text}");
        }
    }

    #[test]
    fn the_oldest_bar_written_again_and_the_oldest_kept_count_from_the_newest() {
        let now = datetime!(2026-12-21 15:07:42.5 UTC);
        assert_eq!(
            BarInterval::ALL.map(|interval| interval.oldest_rewritten(now)),
            [
                datetime!(2026-12-21 15:04 UTC),
                datetime!(2026-12-21 13:00 UTC),
                datetime!(2026-12-20 05:00 UTC),
            ]
        );
        assert_eq!(
            BarInterval::ALL.map(|interval| interval.oldest_kept(now)),
            [
                Some(datetime!(2026-11-21 15:06 UTC)),
                Some(datetime!(2024-12-21 15:00 UTC)),
                None,
            ]
        );
    }

    #[test]
    fn the_first_fill_goes_back_1000_minutes_the_hours_that_are_kept_and_the_days_since_2011() {
        let now = datetime!(2026-12-21 15:07:42.5 UTC);
        assert_eq!(
            BarInterval::ALL.map(|interval| interval.filled_from(now)),
            [
                datetime!(2026-12-20 22:27 UTC),
                datetime!(2024-12-21 15:00 UTC),
                datetime!(2011-08-01 05:00 UTC),
            ]
        );
    }

    #[test]
    fn a_window_holds_as_many_bars_as_it_has_intervals_with_the_one_under_way() {
        // On a bar's start and within a bar: neither holds a bar more.
        for now in [
            datetime!(2026-12-22 05:00 UTC),
            datetime!(2026-12-22 15:07:30 UTC),
        ] {
            for interval in BarInterval::ALL {
                let starts = interval.starts_within(Duration::days(7), now);
                let under_way = starts.end - interval.duration();
                assert!(under_way <= now && now < starts.end, "{interval:?}");
                assert_eq!(starts.end - starts.start, Duration::days(7));
            }
        }
        let days = BarInterval::Day.starts_within(Duration::DAY, datetime!(2026-12-22 04:59 UTC));
        assert_eq!(days.start, datetime!(2026-12-21 05:00 UTC));
    }

    #[test]
    fn the_newest_bar_is_the_last_minute_closed_and_the_hour_and_the_bogota_day_under_way() {
        let starts = |now| BarInterval::ALL.map(|interval| interval.newest_start(now));
        assert_eq!(
            starts(datetime!(2026-12-21 15:07:42.5 UTC)),
            [
                datetime!(2026-12-21 15:06 UTC),
                datetime!(2026-12-21 15:00 UTC),
                datetime!(2026-12-21 05:00 UTC),
            ]
        );
        // One second before Bogotá's midnight, then at it.
        assert_eq!(
            starts(datetime!(2026-12-21 04:59:59 UTC))[2],
            datetime!(2026-12-20 05:00 UTC)
        );
        assert_eq!(
            starts(datetime!(2026-12-21 05:00 UTC)),
            [
                datetime!(2026-12-21 04:59 UTC),
                datetime!(2026-12-21 05:00 UTC),
                datetime!(2026-12-21 05:00 UTC),
            ]
        );
    }
}
