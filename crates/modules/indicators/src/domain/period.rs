//! `Period`: a calendar month, which a figure is of.

use std::fmt;

use thiserror::Error;
use time::{Date, Duration, Month};

/// A calendar month, written `YYYY-MM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Period {
    first_day: Date,
}

/// Why a text or a day is not a `Period`. It never quotes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the period is not a month")]
pub struct NotAMonth;

impl Period {
    /// January 2010, the first month Barras keeps of a series.
    pub const EARLIEST: Self = Self {
        first_day: match Date::from_calendar_date(2010, Month::January, 1) {
            Ok(day) => day,
            // Never reached: a test holds the constant to its month.
            Err(_) => Date::MIN,
        },
    };

    /// The month `day` falls in.
    pub fn containing(day: Date) -> Self {
        Self {
            first_day: day - Duration::days(i64::from(day.day()) - 1),
        }
    }

    /// The month whose first day is `day`, as a stored row names it; no other day names one.
    pub fn from_first_day(day: Date) -> Result<Self, NotAMonth> {
        let period = Self::containing(day);
        (period.first_day == day).then_some(period).ok_or(NotAMonth)
    }

    /// The month `text` writes, as `2026-11` alone.
    pub fn parse(text: &str) -> Result<Self, NotAMonth> {
        let (year, month) = text.split_once('-').ok_or(NotAMonth)?;
        let year = year.parse().map_err(|_| NotAMonth)?;
        let month: u8 = month.parse().map_err(|_| NotAMonth)?;
        let month = Month::try_from(month).map_err(|_| NotAMonth)?;
        let first_day = Date::from_calendar_date(year, month, 1).map_err(|_| NotAMonth)?;
        let period = Self { first_day };
        // The numbers' own parser takes a sign and any number of digits.
        (period.to_string() == text)
            .then_some(period)
            .ok_or(NotAMonth)
    }

    pub fn first_day(self) -> Date {
        self.first_day
    }

    /// The month so many months before; the calendar's first, once there.
    pub fn back(self, months: u16) -> Self {
        (0..months).fold(self, |period, _| {
            let day_before = period.first_day.previous_day();
            day_before.map_or(period, Self::containing)
        })
    }
}

impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let month = u8::from(self.first_day.month());
        write!(f, "{:04}-{month:02}", self.first_day.year())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use time::macros::date;

    use super::*;

    pub(crate) fn period(text: &str) -> Period {
        Period::parse(text).unwrap()
    }

    #[test]
    fn a_month_is_read_as_it_is_written() {
        for text in ["2026-11", "2010-01", "0001-12"] {
            assert_eq!(period(text).to_string(), text);
        }
        assert_eq!(period("2026-11").first_day(), date!(2026 - 11 - 01));
    }

    #[test]
    fn any_other_text_is_no_month() {
        for text in [
            "",
            "2026",
            "2026-13",
            "2026-00",
            "2026-1",
            "+2026-11",
            "2026-+1",
            "26-11",
            "2026-Q1",
            "2026-11-01",
            " 2026-11",
            "02026-11",
        ] {
            assert_eq!(Period::parse(text), Err(NotAMonth), "{text}");
        }
    }

    #[test]
    fn a_day_falls_in_its_month_and_the_first_alone_names_it() {
        for day in [date!(2026 - 11 - 01), date!(2026 - 11 - 30)] {
            assert_eq!(Period::containing(day), period("2026-11"));
        }
        assert_eq!(
            Period::from_first_day(date!(2026 - 11 - 01)),
            Ok(period("2026-11"))
        );
        assert_eq!(
            Period::from_first_day(date!(2026 - 11 - 02)),
            Err(NotAMonth)
        );
    }

    #[test]
    fn it_goes_back_month_by_month_and_no_further_than_the_calendar() {
        assert_eq!(period("2026-12").back(0), period("2026-12"));
        assert_eq!(period("2026-01").back(1), period("2025-12"));
        assert_eq!(period("2026-12").back(24), period("2024-12"));
        let first = Period::containing(Date::MIN);
        assert_eq!(first.back(1), first);
    }

    #[test]
    fn the_earliest_is_january_2010() {
        assert_eq!(Period::EARLIEST, period("2010-01"));
    }
}
