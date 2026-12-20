//! The port for the current time, and the day in Bogotá that an instant falls on.

use time::macros::offset;
use time::{Date, OffsetDateTime, UtcOffset};

#[cfg(any(test, feature = "testing"))]
pub use fixed::FixedClock;

/// Bogotá's offset from UTC, in which Barras reads its days and its schedules. Colombia keeps no
/// daylight saving time, so a fixed offset is exact, and no time-zone database is needed.
pub const BOGOTA: UtcOffset = offset!(-5);

/// The day an instant belongs to for a person in Colombia: the clock is in UTC, whose date turns
/// five hours before theirs.
pub fn bogota_date(at: OffsetDateTime) -> Date {
    // Only an instant within a day of either end of the calendar has no Bogotá form. Its own date
    // is kept: `to_offset` would panic on it.
    at.checked_to_offset(BOGOTA).unwrap_or(at).date()
}

/// The instant a day starts for a person in Colombia, in UTC. A query takes it, rather than name a
/// zone: in Postgres, `AT TIME ZONE '-05'` means five hours to the east.
pub fn bogota_midnight(day: Date) -> OffsetDateTime {
    // Five hours after midnight in UTC is still the same date, so no day is without one.
    day.midnight()
        .assume_offset(BOGOTA)
        .to_offset(UtcOffset::UTC)
}

/// The port every use case reads the time through, so that a test decides what time it is.
pub trait Clock: Send + Sync {
    /// The current instant, in UTC.
    fn now(&self) -> OffsetDateTime;
}

/// The clock of the machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

#[cfg(any(test, feature = "testing"))]
mod fixed {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use time::{Duration, OffsetDateTime, UtcOffset};

    use super::Clock;

    /// A clock for tests: it returns the instant it was given, in UTC as the port
    /// promises, and moves only when told. It moves through a shared reference, so a
    /// test keeps one handle while the code under test holds another.
    #[derive(Debug)]
    pub struct FixedClock {
        now: Mutex<OffsetDateTime>,
    }

    impl FixedClock {
        pub fn new(at: OffsetDateTime) -> Self {
            Self {
                now: Mutex::new(in_utc(at)),
            }
        }

        pub fn set(&self, at: OffsetDateTime) {
            *self.lock() = in_utc(at);
        }

        /// Moves the clock by `duration`, backwards when it is negative. At either end of
        /// what the type can hold it stops there instead of panicking.
        pub fn advance(&self, duration: Duration) {
            let mut now = self.lock();
            *now = now.saturating_add(duration);
        }

        fn lock(&self) -> MutexGuard<'_, OffsetDateTime> {
            // Nothing panics while the lock is held, so it is never poisoned; taking the
            // value either way only spares an `unwrap`.
            self.now.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    impl Clock for FixedClock {
        fn now(&self) -> OffsetDateTime {
            *self.lock()
        }
    }

    /// The same instant at the UTC offset. A test seeded with a local time would
    /// otherwise see another date than production, where the clock is in UTC.
    fn in_utc(at: OffsetDateTime) -> OffsetDateTime {
        // Only an instant within a day of either end of the calendar has no UTC form.
        // It is kept as given: `to_offset` would panic on it.
        at.checked_to_offset(UtcOffset::UTC).unwrap_or(at)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use time::macros::{date, datetime, offset};
    use time::{Date, Duration, PrimitiveDateTime, UtcOffset};

    use super::*;

    fn instant() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    #[test]
    fn the_bogota_day_ends_at_five_in_the_morning_utc() {
        assert_eq!(
            bogota_date(datetime!(2026-12-17 04:59:59 UTC)),
            date!(2026 - 12 - 16)
        );
        assert_eq!(
            bogota_date(datetime!(2026-12-17 05:00:00 UTC)),
            date!(2026 - 12 - 17)
        );
    }

    #[test]
    fn the_bogota_day_is_the_instants_whatever_offset_it_was_given_in() {
        assert_eq!(
            bogota_date(datetime!(2026-12-17 01:00 +02:00)),
            date!(2026 - 12 - 16)
        );
    }

    #[test]
    fn an_instant_whose_bogota_form_is_before_the_calendar_answers_its_own_date() {
        assert_eq!(bogota_date(PrimitiveDateTime::MIN.assume_utc()), Date::MIN);
    }

    #[test]
    fn an_instant_whose_bogota_form_is_past_the_calendar_answers_its_own_date() {
        // West of Bogotá, so that its Bogotá form is later: the last instant in UTC is still
        // within the calendar there.
        let last_west_of_bogota = PrimitiveDateTime::MAX.assume_offset(offset!(-6));
        assert_eq!(bogota_date(last_west_of_bogota), Date::MAX);
    }

    #[test]
    fn a_bogota_day_starts_at_five_in_the_morning_utc() {
        for (day, start) in [
            (date!(2026 - 12 - 17), datetime!(2026-12-17 05:00 UTC)),
            (date!(2026 - 12 - 01), datetime!(2026-12-01 05:00 UTC)),
            (date!(2027 - 01 - 01), datetime!(2027-01-01 05:00 UTC)),
        ] {
            let midnight = bogota_midnight(day);
            assert_eq!(midnight, start);
            assert_eq!(midnight.offset(), UtcOffset::UTC);
            assert_eq!(bogota_date(midnight), day);
            assert_eq!(
                bogota_date(midnight - Duration::NANOSECOND),
                day.previous_day().unwrap()
            );
        }
    }

    #[test]
    fn the_first_and_the_last_day_of_the_calendar_have_a_start() {
        for day in [Date::MIN, Date::MAX] {
            assert_eq!(
                bogota_midnight(day),
                day.with_hms(5, 0, 0).unwrap().assume_utc()
            );
        }
    }

    #[test]
    fn the_system_clock_tells_the_current_time_in_utc() {
        let before = OffsetDateTime::now_utc();
        let now = SystemClock.now();
        let after = OffsetDateTime::now_utc();
        assert!(before <= now && now <= after);
        assert_eq!(now.offset(), UtcOffset::UTC);
    }

    #[test]
    fn a_fixed_clock_returns_what_it_was_given() {
        let clock = FixedClock::new(instant());
        assert_eq!(clock.now(), instant());
        assert_eq!(clock.now(), instant());
    }

    #[test]
    fn a_fixed_clock_tells_the_time_in_utc_whatever_offset_it_was_given() {
        let evening_in_bogota = instant().to_offset(BOGOTA).replace_hour(21).unwrap();
        let clock = FixedClock::new(evening_in_bogota);

        let now = clock.now();
        assert_eq!(now.offset(), UtcOffset::UTC);
        assert_eq!(now, evening_in_bogota);
        // The date is where the two offsets part: it is already tomorrow in UTC.
        assert_eq!(now.date(), evening_in_bogota.date().next_day().unwrap());
    }

    #[test]
    fn a_fixed_clock_stays_in_utc_when_it_is_set_and_advanced() {
        let clock = FixedClock::new(instant());

        clock.set(instant().to_offset(BOGOTA));
        assert_eq!(clock.now().offset(), UtcOffset::UTC);
        assert_eq!(clock.now(), instant());

        clock.advance(Duration::hours(30));
        assert_eq!(clock.now().offset(), UtcOffset::UTC);
        assert_eq!(clock.now(), instant() + Duration::hours(30));
    }

    #[test]
    fn an_instant_too_late_to_have_a_utc_form_is_kept_as_given() {
        let last_in_bogota = PrimitiveDateTime::MAX.assume_offset(BOGOTA);
        let clock = FixedClock::new(last_in_bogota);
        assert_eq!(clock.now(), last_in_bogota);
        clock.set(last_in_bogota);
        assert_eq!(clock.now(), last_in_bogota);
    }

    #[test]
    fn a_fixed_clock_moves_only_when_told() {
        let clock = FixedClock::new(instant());

        clock.advance(Duration::minutes(15));
        assert_eq!(clock.now(), instant() + Duration::minutes(15));

        clock.advance(Duration::minutes(-20));
        assert_eq!(clock.now(), instant() - Duration::minutes(5));

        clock.set(instant() + Duration::days(30));
        assert_eq!(clock.now(), instant() + Duration::days(30));
    }

    #[test]
    fn a_fixed_clock_is_moved_while_a_use_case_holds_it_as_the_port() {
        let clock = Arc::new(FixedClock::new(instant()));
        let port: Arc<dyn Clock> = clock.clone();

        clock.advance(Duration::days(1));

        assert_eq!(port.now(), instant() + Duration::days(1));
    }

    #[test]
    fn advancing_past_the_last_instant_stops_there() {
        let clock = FixedClock::new(instant());
        clock.advance(Duration::MAX);
        let last = clock.now();
        assert!(last > instant());
        clock.advance(Duration::MAX);
        assert_eq!(clock.now(), last);
    }
}
