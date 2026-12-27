//! `Chart`: which bars a chart asks for, and at a given time which those are (BAR-32 spec §3.8;
//! BAR-56 plan R1 to R3).

use std::ops::Range;

use barras_kernel::{Feature, bogota_date, bogota_midnight};
use time::{Date, Duration, OffsetDateTime};

use super::bar_interval::BarInterval;
use super::bar_range::BarRange;
use super::errors::MarketsError;

/// The most days a chart of everything holds: past them it goes by weeks.
const MOST_DAYS: u32 = 1_000;

const MONTH: Duration = Duration::days(30);

/// What a chart asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chart {
    /// What a range holds, back from now.
    Back(BarRange),
    /// The hours of the 30 days that end where the day of Bogotá starts.
    MonthBefore(Date),
}

/// The bars of a chart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChartBars {
    /// The kept bars of an interval whose start is in the span.
    Span(BarInterval, Range<OffsetDateTime>),
    /// Every day: one bar each when the oldest starts at `daily_from` or later, and one a week
    /// otherwise.
    Every { daily_from: OffsetDateTime },
}

impl Chart {
    /// The feature a plan needs to see it; none when every plan does.
    pub fn feature(self) -> Option<Feature> {
        match self {
            Self::Back(range) => range.feature(),
            Self::MonthBefore(_) => Some(Feature::FullHistory),
        }
    }

    /// The bars it holds at a time. A month that ends after tomorrow starts, or more than the 2 years
    /// back that the hours are kept, is refused.
    pub fn bars(self, now: OffsetDateTime) -> Result<ChartBars, MarketsError> {
        let back = |interval: BarInterval, window| {
            ChartBars::Span(interval, interval.starts_within(window, now))
        };
        Ok(match self {
            Self::Back(BarRange::Day) => back(BarInterval::Minute, Duration::DAY),
            Self::Back(BarRange::Week) => back(BarInterval::Hour, Duration::WEEK),
            Self::Back(BarRange::Month) => back(BarInterval::Hour, MONTH),
            Self::Back(BarRange::Year) => back(BarInterval::Day, Duration::days(366)),
            Self::Back(BarRange::All) => {
                let day = BarInterval::Day;
                let daily_from = day.newest_start(now) - day.duration() * (MOST_DAYS - 1);
                ChartBars::Every { daily_from }
            }
            Self::MonthBefore(day) => {
                let tomorrow = bogota_date(now + Duration::DAY);
                let oldest = BarInterval::Hour.oldest_kept(now).map(bogota_date);
                if day > tomorrow || oldest.is_some_and(|oldest| day < oldest) {
                    return Err(MarketsError::ChartDateNotValid);
                }
                let end = bogota_midnight(day);
                ChartBars::Span(BarInterval::Hour, end - MONTH..end)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime};

    use super::*;

    const NOW: OffsetDateTime = datetime!(2026-12-22 15:07:30 UTC);

    #[test]
    fn each_range_has_its_interval_and_its_most_bars() {
        for (range, interval, most) in [
            (BarRange::Day, BarInterval::Minute, 1_440),
            (BarRange::Week, BarInterval::Hour, 168),
            (BarRange::Month, BarInterval::Hour, 720),
            (BarRange::Year, BarInterval::Day, 366),
        ] {
            let ChartBars::Span(of, starts) = Chart::Back(range).bars(NOW).unwrap() else {
                panic!("{range:?} is of kept bars");
            };
            assert_eq!(of, interval);
            assert_eq!(starts.end - starts.start, interval.duration() * most);
            assert!(starts.contains(&interval.newest_start(NOW)), "{range:?}");
        }
    }

    #[test]
    fn everything_goes_by_days_while_the_oldest_leaves_1000_with_todays() {
        assert_eq!(
            Chart::Back(BarRange::All).bars(NOW).unwrap(),
            ChartBars::Every {
                daily_from: datetime!(2024-03-28 05:00 UTC)
            }
        );
        let days = date!(2026 - 12 - 22) - date!(2024 - 03 - 28);
        assert_eq!(days.whole_days() + 1, 1_000);
    }

    #[test]
    fn a_month_before_a_day_ends_where_it_starts_in_bogota() {
        assert_eq!(
            Chart::MonthBefore(date!(2026 - 03 - 15)).bars(NOW).unwrap(),
            ChartBars::Span(
                BarInterval::Hour,
                datetime!(2026-02-13 05:00 UTC)..datetime!(2026-03-15 05:00 UTC)
            )
        );
    }

    #[test]
    fn a_month_ends_from_2_years_back_to_the_start_of_tomorrow_as_bogota_counts_the_days() {
        // 23:59 of the 21st in Bogotá, and its midnight a minute later.
        for (now, oldest, newest) in [
            (
                datetime!(2026-12-22 04:59 UTC),
                date!(2024 - 12 - 21),
                date!(2026 - 12 - 22),
            ),
            (
                datetime!(2026-12-22 05:00 UTC),
                date!(2024 - 12 - 22),
                date!(2026 - 12 - 23),
            ),
        ] {
            let month = |day| Chart::MonthBefore(day).bars(now);
            assert!(month(oldest).is_ok() && month(newest).is_ok(), "{now}");
            for day in [
                oldest.previous_day().unwrap(),
                newest.next_day().unwrap(),
                Date::MIN,
                Date::MAX,
            ] {
                let refused = month(day);
                assert!(
                    matches!(refused, Err(MarketsError::ChartDateNotValid)),
                    "{day}"
                );
            }
        }
    }

    #[test]
    fn a_month_before_a_day_needs_the_full_history_which_the_last_month_does_not() {
        let before = Chart::MonthBefore(date!(2026 - 03 - 15));
        assert_eq!(before.feature(), Some(Feature::FullHistory));
        assert_eq!(Chart::Back(BarRange::Month).feature(), None);
        assert_eq!(
            Chart::Back(BarRange::All).feature(),
            Some(Feature::FullHistory)
        );
    }
}
