//! When something a person records may have occurred, a movement, a transaction or a contribution, and
//! the instant it is recorded at (BAR-24 plan R2; BAR-43 spec §3.2; BAR-50 spec §3.3).

use thiserror::Error;
use time::{Duration, OffsetDateTime, UtcOffset};

use crate::bogota_date;

/// How far after the server's clock a date may be: a phone's clock runs ahead of it, and a
/// record dated "now" would be refused for that alone.
const FORGIVEN: Duration = Duration::minutes(5);

/// The first year a record may be dated in, on the Bogotá calendar.
const FIRST_YEAR: i32 = 1900;

/// The date is in the future, past what is forgiven, or before 1900. What was dated says which code
/// that is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a date is neither in the future nor before 1900")]
pub struct DateNotValid;

/// The instant to record for what the person dates `occurred_at`, when the clock says
/// `now`: the one sent, or the clock's when the one sent is after it by `FORGIVEN` at most, so
/// that no record is ever in the future. Both are cut to the microsecond first, and the instant
/// is given in UTC, whatever the offset sent: it is what Postgres keeps and gives back, so the
/// answer to a record is what the list answers later.
pub fn recorded_at(
    occurred_at: OffsetDateTime,
    now: OffsetDateTime,
) -> Result<OffsetDateTime, DateNotValid> {
    let occurred_at = occurred_at.truncate_to_microsecond();
    let now = now.truncate_to_microsecond();
    // Subtracted, never added to the clock: a difference of two instants cannot overflow.
    if occurred_at - now > FORGIVEN || !is_in_range(occurred_at) {
        return Err(DateNotValid);
    }
    // `to_offset` panics on an instant its offset takes out of the calendar: this one lies between
    // 1900 and the clock's.
    Ok(occurred_at.min(now).to_offset(UtcOffset::UTC))
}

/// Whether the tables can hold `at`: from 1900 in Bogotá to the end of 9999 in UTC. Unlike
/// `recorded_at`, it lets a date in the future through, which the person corrects.
pub fn is_storable(at: OffsetDateTime) -> bool {
    /// 10000-01-01 00:00:00 UTC, which the calendar of `time` cannot write.
    const END: i64 = 253_402_300_800;
    at.unix_timestamp() < END && is_in_range(at)
}

/// Whether `at` falls on 1 January 1900 in Bogotá or later.
pub fn is_in_range(at: OffsetDateTime) -> bool {
    bogota_date(at).year() >= FIRST_YEAR
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-19 12:00:00.000000 UTC.
    const NOW: OffsetDateTime = match OffsetDateTime::from_unix_timestamp(1_797_681_600) {
        Ok(now) => now,
        Err(_) => OffsetDateTime::UNIX_EPOCH,
    };
    const MICROSECOND: Duration = Duration::microseconds(1);
    const NANOSECOND: Duration = Duration::nanoseconds(1);

    /// Midnight of 1 January 1900 in Bogotá, which is five hours behind UTC.
    fn first_instant() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(-2_208_970_800).unwrap()
    }

    fn recorded(occurred_at: OffsetDateTime) -> OffsetDateTime {
        recorded_at(occurred_at, NOW).unwrap()
    }

    fn assert_refused(occurred_at: OffsetDateTime) {
        assert_eq!(recorded_at(occurred_at, NOW), Err(DateNotValid));
    }

    #[test]
    fn the_clock_s_instant_and_any_before_it_are_recorded_as_they_are() {
        for before in [Duration::ZERO, MICROSECOND, Duration::days(400)] {
            assert_eq!(recorded(NOW - before), NOW - before);
        }
    }

    #[test]
    fn an_instant_up_to_5_minutes_after_the_clock_is_recorded_as_the_clock_s() {
        for after in [MICROSECOND, Duration::minutes(5)] {
            assert_eq!(recorded(NOW + after), NOW);
        }
    }

    #[test]
    fn an_instant_more_than_5_minutes_after_the_clock_is_refused() {
        assert_refused(NOW + Duration::minutes(5) + MICROSECOND);
        assert_refused(NOW + Duration::days(1));
    }

    #[test]
    fn the_first_instant_of_1900_in_bogota_is_recorded_and_the_one_before_refused() {
        assert_eq!(recorded(first_instant()), first_instant());
        assert_refused(first_instant() - MICROSECOND);
    }

    #[test]
    fn the_instant_sent_is_cut_to_the_microsecond() {
        let sent = NOW - Duration::days(1);
        assert_eq!(recorded(sent + NANOSECOND * 999), sent);
        assert_eq!(recorded(sent - NANOSECOND), sent - MICROSECOND);
        // Cut before it is judged: what is left is exactly 5 minutes.
        assert_eq!(recorded(NOW + Duration::minutes(5) + NANOSECOND * 999), NOW);
        assert_refused(first_instant() - NANOSECOND);
    }

    #[test]
    fn the_clock_s_instant_is_cut_to_the_microsecond() {
        let now = NOW + NANOSECOND * 999;
        assert_eq!(recorded_at(now, now).unwrap(), NOW);
        assert_eq!(recorded_at(now + Duration::minutes(1), now).unwrap(), NOW);
    }

    #[test]
    fn the_rule_reads_the_instant_whatever_its_offset() {
        let bogota = UtcOffset::from_hms(-5, 0, 0).unwrap();
        assert_eq!(recorded(NOW.to_offset(bogota)), NOW);
        assert_eq!(recorded(first_instant().to_offset(bogota)), first_instant());
    }

    #[test]
    fn the_instant_is_recorded_in_utc_whatever_the_offset_sent() {
        let bogota = UtcOffset::from_hms(-5, 0, 0).unwrap();
        // The clock's own instant is the tie in which the one sent could be kept as it came.
        for sent in [NOW, NOW - Duration::days(1), first_instant()] {
            let recorded = recorded(sent.to_offset(bogota));
            assert_eq!((recorded, recorded.offset()), (sent, UtcOffset::UTC));
        }
    }

    #[test]
    fn the_ends_of_what_time_holds_are_refused_without_a_panic() {
        use time::{Date, Time};
        for end in [Date::MIN, Date::MAX] {
            assert_refused(end.with_time(Time::MIDNIGHT).assume_utc());
        }
    }

    #[test]
    fn the_tables_hold_from_1900_in_bogota_to_the_end_of_9999_in_utc() {
        assert!(is_storable(time::macros::datetime!(1900-01-01 00:00 -5)));
        assert!(!is_storable(
            time::macros::datetime!(1899-12-31 23:59:59 -5)
        ));
        assert!(is_storable(
            time::macros::datetime!(9999-12-31 22:59:59.999999 -1)
        ));
        assert!(!is_storable(time::macros::datetime!(9999-12-31 23:00 -1)));
    }
}
