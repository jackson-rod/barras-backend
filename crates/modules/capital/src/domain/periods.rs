//! `Periods`: the three stretches of time over which Home shows a change (BAR-22 spec §3.10).

use barras_kernel::bogota_midnight;
use time::{Date, Duration, OffsetDateTime};

/// One thing for each period: one day, seven days and thirty days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Periods<T> {
    pub one_day: T,
    pub seven_days: T,
    pub thirty_days: T,
}

impl Periods<Date> {
    /// The baseline day of each period: the one whose close the figures of `today` are compared
    /// with.
    pub fn before(today: Date) -> Self {
        let days_ago = |days| today.saturating_sub(Duration::days(days));
        Self {
            one_day: days_ago(1),
            seven_days: days_ago(7),
            thirty_days: days_ago(30),
        }
    }
}

impl<T> Periods<T> {
    pub fn as_ref(&self) -> Periods<&T> {
        Periods {
            one_day: &self.one_day,
            seven_days: &self.seven_days,
            thirty_days: &self.thirty_days,
        }
    }

    /// Each period's thing beside the other's.
    pub fn zip<U>(self, other: Periods<U>) -> Periods<(T, U)> {
        Periods {
            one_day: (self.one_day, other.one_day),
            seven_days: (self.seven_days, other.seven_days),
            thirty_days: (self.thirty_days, other.thirty_days),
        }
    }

    pub fn map<U>(self, mut each: impl FnMut(T) -> U) -> Periods<U> {
        Periods {
            one_day: each(self.one_day),
            seven_days: each(self.seven_days),
            thirty_days: each(self.thirty_days),
        }
    }

    pub fn try_map<U, E>(self, mut each: impl FnMut(T) -> Result<U, E>) -> Result<Periods<U>, E> {
        Ok(Periods {
            one_day: each(self.one_day)?,
            seven_days: each(self.seven_days)?,
            thirty_days: each(self.thirty_days)?,
        })
    }
}

/// The first instant after a Bogotá day: what is dated before it is dated on or before the day.
pub fn end_of(day: Date) -> OffsetDateTime {
    bogota_midnight(day.next_day().unwrap_or(Date::MAX))
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime};

    use super::*;

    #[test]
    fn each_baseline_is_so_many_days_before_today() {
        assert_eq!(
            Periods::before(date!(2026 - 03 - 01)),
            Periods {
                one_day: date!(2026 - 02 - 28),
                seven_days: date!(2026 - 02 - 22),
                thirty_days: date!(2026 - 01 - 30),
            }
        );
    }

    #[test]
    fn no_baseline_is_before_the_calendar() {
        let first = Periods::before(Date::MIN);
        assert_eq!(first.one_day, Date::MIN);
        assert_eq!(first.thirty_days, Date::MIN);
    }

    #[test]
    fn each_period_keeps_its_place() {
        let periods = Periods {
            one_day: 1,
            seven_days: 7,
            thirty_days: 30,
        };
        let doubled = Periods {
            one_day: 2,
            seven_days: 14,
            thirty_days: 60,
        };
        assert_eq!(periods.as_ref().map(|days| days * 2), doubled);
        assert_eq!(periods.try_map(|days| Ok::<_, i32>(days * 2)), Ok(doubled));
        let pairs = periods.zip(doubled).map(|(days, twice)| twice - days);
        assert_eq!(pairs, periods);
        for stop in [1, 7, 30] {
            let stopped = periods.try_map(|days| if days == stop { Err(days) } else { Ok(days) });
            assert_eq!(stopped, Err(stop));
        }
    }

    #[test]
    fn a_day_ends_at_the_next_midnight_in_bogota() {
        assert_eq!(
            end_of(date!(2026 - 12 - 31)),
            datetime!(2027-01-01 05:00 UTC)
        );
        // The calendar's last day has no next: its own start stands for its end.
        assert_eq!(end_of(Date::MAX), bogota_midnight(Date::MAX));
    }
}
