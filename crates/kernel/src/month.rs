//! `Month`: a month of the calendar, as `2026-12` (BAR-43 spec §3.5; BAR-44 plan R7).

use std::fmt;

use thiserror::Error;
use time::Date;

/// A month of the calendar, of no time zone: whose month it is says when it starts and ends. Kept
/// as its first day, so that none is without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Month(Date);

/// The text is not a month. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a month is a year of 4 digits, a hyphen and a month from 01 to 12")]
pub struct MonthError;

impl Month {
    /// Reads the form `Display` writes and no other: `YYYY-MM`.
    pub fn parse(text: &str) -> Result<Self, MonthError> {
        let (year, month) = text.split_once('-').ok_or(MonthError)?;
        let digits = |text: &str, count: usize| {
            text.len() == count && text.bytes().all(|byte| byte.is_ascii_digit())
        };
        if !digits(year, 4) || !digits(month, 2) {
            return Err(MonthError);
        }
        let year: i32 = year.parse().map_err(|_| MonthError)?;
        let month: u8 = month.parse().map_err(|_| MonthError)?;
        let month = time::Month::try_from(month).map_err(|_| MonthError)?;
        Date::from_calendar_date(year, month, 1)
            .map(Self)
            .map_err(|_| MonthError)
    }

    /// The first day of the month.
    pub fn first_day(self) -> Date {
        self.0
    }
}

impl fmt::Display for Month {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.0.year(), u8::from(self.0.month()))
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    #[test]
    fn a_month_is_read_and_written_in_one_form() {
        for (text, first_day) in [
            ("2026-12", date!(2026 - 12 - 01)),
            ("2028-02", date!(2028 - 02 - 01)),
            ("0001-01", date!(0001 - 01 - 01)),
            ("9999-12", date!(9999 - 12 - 01)),
        ] {
            let month = Month::parse(text).unwrap();
            assert_eq!(month.first_day(), first_day);
            assert_eq!(month.to_string(), text);
        }
    }

    #[test]
    fn any_other_text_is_refused() {
        for text in [
            "",
            "2026",
            "2026-",
            "-12",
            "2026-00",
            "2026-13",
            "2026-1",
            "26-12",
            "2026-012",
            "+026-12",
            "2026-+1",
            "2026-12-01",
            " 2026-12",
            "2026/12",
            "２０２６-12",
        ] {
            assert_eq!(Month::parse(text), Err(MonthError), "{text:?}");
        }
    }

    #[test]
    fn months_stand_in_the_order_of_the_calendar() {
        let month = |text| Month::parse(text).unwrap();
        assert!(month("2026-12") < month("2027-01"));
        assert!(month("2026-02") < month("2026-10"));
    }

    #[test]
    fn a_refusal_never_quotes_the_text() {
        let message = Month::parse("Mars-26").unwrap_err().to_string();
        assert!(!message.contains("Mars"), "{message}");
    }
}
