//! The schedules of the jobs: which instants are a job's slots, in Bogotá time (spec §3.2).

use std::time::Duration;

use time::macros::offset;
use time::{Date, Month, OffsetDateTime, Time, UtcOffset};

/// Bogotá's offset from UTC, in which the calendar schedules are read. Colombia keeps no daylight
/// saving time, so a fixed offset is exact, and no time-zone database is needed (spec §3.2).
pub const BOGOTA: UtcOffset = offset!(-5);

/// Where the grid of [`Schedule::Every`] starts: midnight of 1 January 1970 in Bogotá, in
/// nanoseconds since the Unix epoch.
const GRID_ORIGIN_NANOS: i128 = 5 * 3_600 * 1_000_000_000;

/// When a job runs: the instants of its schedule, its slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schedule {
    /// Every interval, on a grid counted from midnight of 1 January 1970 in Bogotá. So every
    /// instance agrees on the slots, and an interval that divides a day falls at the same times
    /// each day: every 15 minutes is at :00, :15, :30 and :45. An interval of zero has no slot.
    Every(Duration),
    /// Each day at this time, in Bogotá.
    Daily(Time),
    /// Each month on this day, at this time, in Bogotá. A day past the month's end means the
    /// month's last day: the 31st is the 30th in April, and the 28th or the 29th in February.
    /// A day outside 1 to 31 has no slot.
    Monthly(u8, Time),
}

impl Schedule {
    /// Whether the schedule has slots at all: not with an interval of zero, nor on a day of the
    /// month outside 1 to 31.
    pub(crate) fn has_slots(self) -> bool {
        match self {
            Self::Every(interval) => !interval.is_zero(),
            Self::Daily(_) => true,
            Self::Monthly(day, _) => (1..=31).contains(&day),
        }
    }

    /// The first slot after `at`: `at` itself is never its own next slot. `None` when there is
    /// none, because the schedule has no slot or the calendar ends first. The slot is in UTC, as
    /// the kernel's clock tells the time.
    pub fn next_after(self, at: OffsetDateTime) -> Option<OffsetDateTime> {
        match self {
            Self::Every(interval) => on_grid(interval, at, 1),
            Self::Daily(time) => {
                let today = at.checked_to_offset(BOGOTA)?.date();
                let slot = in_bogota(today, time);
                if slot > at {
                    utc(slot)
                } else {
                    utc(in_bogota(today.next_day()?, time))
                }
            }
            Self::Monthly(day, time) => {
                let local = at.checked_to_offset(BOGOTA)?;
                let slot = monthly(local.year(), local.month(), day, time)?;
                if slot > at {
                    utc(slot)
                } else {
                    let (year, month) = month_after(local.year(), local.month())?;
                    utc(monthly(year, month, day, time)?)
                }
            }
        }
    }

    /// The last slot at or before `at`: `at` is its own when it falls on a slot. `None` when
    /// there is none, because the schedule has no slot or the calendar starts later. The slot is
    /// in UTC.
    pub fn latest_at_or_before(self, at: OffsetDateTime) -> Option<OffsetDateTime> {
        match self {
            Self::Every(interval) => on_grid(interval, at, 0),
            Self::Daily(time) => {
                let today = at.checked_to_offset(BOGOTA)?.date();
                let slot = in_bogota(today, time);
                if slot <= at {
                    utc(slot)
                } else {
                    utc(in_bogota(today.previous_day()?, time))
                }
            }
            Self::Monthly(day, time) => {
                let local = at.checked_to_offset(BOGOTA)?;
                let slot = monthly(local.year(), local.month(), day, time)?;
                if slot <= at {
                    utc(slot)
                } else {
                    let (year, month) = month_before(local.year(), local.month())?;
                    utc(monthly(year, month, day, time)?)
                }
            }
        }
    }
}

/// The slot of the grid of `interval` that is `ahead` slots after the last one at or before
/// `at`; `None` for an interval of zero, or past either end of the calendar.
fn on_grid(interval: Duration, at: OffsetDateTime, ahead: i128) -> Option<OffsetDateTime> {
    let step = i128::try_from(interval.as_nanos())
        .ok()
        .filter(|step| *step > 0)?;
    // Euclid's division rounds down before the origin too, so a slot is never after `at`.
    let slots = (at.unix_timestamp_nanos() - GRID_ORIGIN_NANOS).div_euclid(step) + ahead;
    let nanos = slots.checked_mul(step)?.checked_add(GRID_ORIGIN_NANOS)?;
    OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()
}

/// The slot of `Monthly(day, time)` in that month, in Bogotá; `None` for a day outside 1 to 31.
fn monthly(year: i32, month: Month, day: u8, time: Time) -> Option<OffsetDateTime> {
    if !(1..=31).contains(&day) {
        return None;
    }
    let date = Date::from_calendar_date(year, month, day.min(month.length(year))).ok()?;
    Some(in_bogota(date, time))
}

fn month_after(year: i32, month: Month) -> Option<(i32, Month)> {
    match month {
        Month::December => Some((year.checked_add(1)?, Month::January)),
        _ => Some((year, month.next())),
    }
}

fn month_before(year: i32, month: Month) -> Option<(i32, Month)> {
    match month {
        Month::January => Some((year.checked_sub(1)?, Month::December)),
        _ => Some((year, month.previous())),
    }
}

/// `time` on `date`, in Bogotá.
fn in_bogota(date: Date, time: Time) -> OffsetDateTime {
    date.with_time(time).assume_offset(BOGOTA)
}

/// The same instant in UTC; `None` for one within a day of either end of the calendar, which has
/// no UTC form.
fn utc(at: OffsetDateTime) -> Option<OffsetDateTime> {
    at.checked_to_offset(UtcOffset::UTC)
}

#[cfg(test)]
mod tests {
    use time::PrimitiveDateTime;
    use time::macros::{datetime, time};

    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    fn every(minutes: u64) -> Schedule {
        Schedule::Every(MINUTE * u32::try_from(minutes).unwrap())
    }

    #[test]
    fn bogota_is_five_hours_behind_utc() {
        assert_eq!(BOGOTA.whole_seconds(), -5 * 3_600);
    }

    #[test]
    fn an_interval_counts_its_slots_from_midnight_in_bogota() {
        let every_six_hours = every(6 * 60);
        let at = datetime!(2026-12-08 07:30 -5);

        assert_eq!(
            every_six_hours.latest_at_or_before(at),
            Some(datetime!(2026-12-08 06:00 -5))
        );
        assert_eq!(
            every_six_hours.next_after(at),
            Some(datetime!(2026-12-08 12:00 -5))
        );
    }

    #[test]
    fn every_quarter_of_an_hour_falls_on_the_quarter_hours() {
        let at = datetime!(2026-12-08 18:07:13.5 -5);

        assert_eq!(
            every(15).latest_at_or_before(at),
            Some(datetime!(2026-12-08 18:00 -5))
        );
        assert_eq!(
            every(15).next_after(at),
            Some(datetime!(2026-12-08 18:15 -5))
        );
    }

    #[test]
    fn an_interval_that_does_not_divide_a_day_runs_on_across_midnight() {
        // 2026-12-08 is 20,795 days after 1970-01-01, and 20,795 × 1,440 minutes leaves 4 over
        // sevens: the grid of seven minutes crosses that midnight 4 minutes after a slot.
        let midnight = datetime!(2026-12-08 00:00 -5);

        assert_eq!(
            every(7).latest_at_or_before(midnight),
            Some(datetime!(2026-12-07 23:56 -5))
        );
        assert_eq!(
            every(7).next_after(midnight),
            Some(datetime!(2026-12-08 00:03 -5))
        );
    }

    #[test]
    fn the_slots_of_an_interval_are_one_interval_apart_around_any_instant() {
        let instants = [
            datetime!(1969-07-20 20:17:40 UTC),
            datetime!(2026-12-08 18:00 -5),
            datetime!(2026-12-08 18:00:00.000000001 -5),
            datetime!(2031-02-28 23:59:59.999 UTC),
        ];
        for interval in [
            Duration::from_secs(1),
            MINUTE * 7,
            MINUTE * 60,
            MINUTE * 1_441,
        ] {
            for at in instants {
                let latest = Schedule::Every(interval).latest_at_or_before(at).unwrap();
                let next = Schedule::Every(interval).next_after(at).unwrap();
                assert!(latest <= at && at < next, "{interval:?} around {at}");
                assert_eq!(next - latest, interval, "{interval:?} around {at}");
            }
        }
    }

    #[test]
    fn an_instant_on_a_slot_is_its_own_latest_slot_and_not_its_next() {
        let slot = datetime!(2026-12-08 18:00 -5);
        let cases = [
            (every(15), datetime!(2026-12-08 18:15 -5)),
            (
                Schedule::Daily(time!(18:00)),
                datetime!(2026-12-09 18:00 -5),
            ),
            (
                Schedule::Monthly(8, time!(18:00)),
                datetime!(2027-01-08 18:00 -5),
            ),
        ];
        for (schedule, next) in cases {
            assert_eq!(
                schedule.latest_at_or_before(slot),
                Some(slot),
                "{schedule:?}"
            );
            assert_eq!(schedule.next_after(slot), Some(next), "{schedule:?}");
        }
    }

    #[test]
    fn a_daily_slot_is_today_until_its_time_then_tomorrow() {
        let daily = Schedule::Daily(time!(18:00));

        let before = datetime!(2026-12-08 17:59:59 -5);
        assert_eq!(
            daily.next_after(before),
            Some(datetime!(2026-12-08 18:00 -5))
        );
        assert_eq!(
            daily.latest_at_or_before(before),
            Some(datetime!(2026-12-07 18:00 -5))
        );

        let after = datetime!(2026-12-08 18:00:01 -5);
        assert_eq!(
            daily.next_after(after),
            Some(datetime!(2026-12-09 18:00 -5))
        );
        assert_eq!(
            daily.latest_at_or_before(after),
            Some(datetime!(2026-12-08 18:00 -5))
        );
    }

    #[test]
    fn a_daily_slot_is_read_on_the_date_in_bogota_not_in_utc() {
        // 01:00 in UTC is still 20:00 of the day before in Bogotá.
        let evening = datetime!(2026-12-09 01:00 UTC);
        let daily = Schedule::Daily(time!(18:00));
        assert_eq!(
            daily.next_after(evening),
            Some(datetime!(2026-12-09 18:00 -5))
        );
        assert_eq!(
            daily.latest_at_or_before(evening),
            Some(datetime!(2026-12-08 18:00 -5))
        );

        // 06:00 in UTC is 01:00 in Bogotá, an hour before a slot at 02:00.
        let night = datetime!(2026-12-09 06:00 UTC);
        let daily = Schedule::Daily(time!(02:00));
        assert_eq!(
            daily.next_after(night),
            Some(datetime!(2026-12-09 02:00 -5))
        );
        assert_eq!(
            daily.latest_at_or_before(night),
            Some(datetime!(2026-12-08 02:00 -5))
        );
    }

    #[test]
    fn a_day_past_the_end_of_a_month_means_its_last_day() {
        let cases = [
            (
                31,
                datetime!(2027-01-01 00:00 -5),
                datetime!(2027-01-31 06:00 -5),
            ),
            (
                31,
                datetime!(2027-02-01 00:00 -5),
                datetime!(2027-02-28 06:00 -5),
            ),
            (
                31,
                datetime!(2028-02-01 00:00 -5),
                datetime!(2028-02-29 06:00 -5),
            ),
            (
                31,
                datetime!(2027-04-01 00:00 -5),
                datetime!(2027-04-30 06:00 -5),
            ),
            (
                30,
                datetime!(2027-02-01 00:00 -5),
                datetime!(2027-02-28 06:00 -5),
            ),
            (
                29,
                datetime!(2027-02-01 00:00 -5),
                datetime!(2027-02-28 06:00 -5),
            ),
            (
                29,
                datetime!(2028-02-01 00:00 -5),
                datetime!(2028-02-29 06:00 -5),
            ),
            (
                28,
                datetime!(2028-02-01 00:00 -5),
                datetime!(2028-02-28 06:00 -5),
            ),
        ];
        for (day, at, slot) in cases {
            let monthly = Schedule::Monthly(day, time!(06:00));
            assert_eq!(monthly.next_after(at), Some(slot), "day {day} after {at}");
        }
    }

    #[test]
    fn the_months_before_and_after_a_slot_keep_the_rule_of_the_last_day() {
        let on_the_31st = Schedule::Monthly(31, time!(06:00));

        let cases = [
            (
                datetime!(2027-01-31 06:00 -5),
                datetime!(2027-02-28 06:00 -5),
            ),
            (
                datetime!(2027-02-28 06:00 -5),
                datetime!(2027-03-31 06:00 -5),
            ),
            (
                datetime!(2026-12-31 06:00 -5),
                datetime!(2027-01-31 06:00 -5),
            ),
        ];
        for (at, next) in cases {
            assert_eq!(on_the_31st.next_after(at), Some(next), "after {at}");
        }

        let cases = [
            (
                datetime!(2027-03-15 00:00 -5),
                datetime!(2027-02-28 06:00 -5),
            ),
            (
                datetime!(2027-05-31 05:59 -5),
                datetime!(2027-04-30 06:00 -5),
            ),
            (
                datetime!(2027-01-15 00:00 -5),
                datetime!(2026-12-31 06:00 -5),
            ),
        ];
        for (at, latest) in cases {
            assert_eq!(
                on_the_31st.latest_at_or_before(at),
                Some(latest),
                "at or before {at}"
            );
        }
    }

    #[test]
    fn a_monthly_slot_is_read_on_the_date_in_bogota_not_in_utc() {
        // 04:00 on New Year's Day in UTC is still 23:00 on New Year's Eve in Bogotá.
        let at = datetime!(2027-01-01 04:00 UTC);
        let monthly = Schedule::Monthly(1, time!(00:00));

        assert_eq!(monthly.next_after(at), Some(datetime!(2027-01-01 00:00 -5)));
        assert_eq!(
            monthly.latest_at_or_before(at),
            Some(datetime!(2026-12-01 00:00 -5))
        );
    }

    #[test]
    fn every_slot_is_told_in_utc_whatever_offset_the_instant_has() {
        let in_bogota = datetime!(2026-12-08 07:30 -5);
        let in_utc = datetime!(2026-12-08 12:30 UTC);
        let schedules = [
            every(15),
            Schedule::Daily(time!(18:00)),
            Schedule::Monthly(31, time!(06:00)),
        ];
        for schedule in schedules {
            for slot in [
                schedule.next_after(in_bogota),
                schedule.latest_at_or_before(in_bogota),
            ] {
                assert_eq!(slot.unwrap().offset(), UtcOffset::UTC, "{schedule:?}");
            }
            assert_eq!(schedule.next_after(in_bogota), schedule.next_after(in_utc));
            assert_eq!(
                schedule.latest_at_or_before(in_bogota),
                schedule.latest_at_or_before(in_utc)
            );
        }
    }

    #[test]
    fn a_schedule_without_slots_has_neither_a_next_slot_nor_a_latest_one() {
        let at = datetime!(2026-12-08 18:00 -5);
        let schedules = [
            Schedule::Every(Duration::ZERO),
            Schedule::Monthly(0, time!(06:00)),
            Schedule::Monthly(32, time!(06:00)),
        ];
        for schedule in schedules {
            assert_eq!(schedule.next_after(at), None, "{schedule:?}");
            assert_eq!(schedule.latest_at_or_before(at), None, "{schedule:?}");
        }
    }

    #[test]
    fn past_either_end_of_the_calendar_there_is_no_slot() {
        let last = PrimitiveDateTime::MAX.assume_utc();
        let first = PrimitiveDateTime::MIN.assume_utc();
        let schedules = [
            // Bogotá's midnights: the one before the first instant, at 19:00 in Bogotá, falls a
            // day before the calendar starts, and the one after the last falls after it ends.
            every(24 * 60),
            Schedule::Daily(time!(18:00)),
            Schedule::Monthly(31, time!(18:00)),
        ];
        for schedule in schedules {
            assert_eq!(schedule.next_after(last), None, "{schedule:?}");
            assert_eq!(schedule.latest_at_or_before(first), None, "{schedule:?}");
        }
    }
}
