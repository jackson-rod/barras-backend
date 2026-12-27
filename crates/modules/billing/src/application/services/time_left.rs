//! The time one request has for its readings (BAR-54 plan R8b).

use std::time::Duration;

use barras_kernel::Clock;
use time::OffsetDateTime;

use crate::domain::errors::BillingError;

/// For all that one request reads: with the queries around it, under the 5 seconds after which the
/// server answers `REQUEST_TIMEOUT`, which says nothing of billing. A long wait for the person's row
/// or for a connection can still pass them.
const REQUEST_READINGS: Duration = Duration::from_millis(3_500);

/// Shared by the readings of one request, so that the last has what the others left.
pub(crate) struct TimeLeft<'a> {
    clock: &'a dyn Clock,
    ends_at: OffsetDateTime,
}

impl<'a> TimeLeft<'a> {
    pub(crate) fn of_a_request(clock: &'a dyn Clock) -> Self {
        Self {
            clock,
            ends_at: clock.now() + REQUEST_READINGS,
        }
    }

    /// The time the next reading may take, or `Unavailable` when none is left.
    pub(crate) fn next(&self) -> Result<Duration, BillingError> {
        // Negative past the end, which no `std` duration is.
        Duration::try_from(self.ends_at - self.clock.now())
            .ok()
            .filter(|left| !left.is_zero())
            .ok_or_else(|| {
                BillingError::Unavailable("the request had no time left for a reading".into())
            })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, FixedClock};

    use super::*;

    #[test]
    fn each_reading_has_what_the_others_left_and_the_last_none() {
        let clock = FixedClock::new(OffsetDateTime::UNIX_EPOCH);
        let time = TimeLeft::of_a_request(&clock);
        assert_eq!(time.next().unwrap(), Duration::from_millis(3_500));

        clock.advance(time::Duration::milliseconds(3_000));
        assert_eq!(time.next().unwrap(), Duration::from_millis(500));

        for _ in 0..2 {
            clock.advance(time::Duration::milliseconds(500));
            assert_eq!(time.next().unwrap_err().code(), "BILLING_UNAVAILABLE");
        }
    }
}
