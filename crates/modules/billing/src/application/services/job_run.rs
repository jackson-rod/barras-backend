//! One run of a job that goes over customers, one at a time.

use barras_kernel::Clock;
use time::{Duration, OffsetDateTime};

/// A page of a job's reads.
pub(crate) const PAGE: u16 = 50;

/// How long RevenueCat has to answer a job about one customer, its retries and the wait for the
/// job's pace included. Nobody waits for it, so it is longer than a request's (BAR-54 plan R8b).
pub(crate) const JOB_ANSWER: std::time::Duration = std::time::Duration::from_secs(20);

/// No customer starts once this much of a run has passed, so that the last ends within the job's
/// deadline of 10 minutes. The next run goes on with the rest.
const RUN: Duration = Duration::minutes(8);

/// A report keeps the errors of this many customers, the first ones, for the job to log.
const FAILURES_KEPT: usize = 10;

pub(crate) struct JobRun<'a> {
    ends_at: OffsetDateTime,
    stopped: &'a (dyn Fn() -> bool + Sync),
    clock: &'a dyn Clock,
}

impl<'a> JobRun<'a> {
    pub(crate) fn start(clock: &'a dyn Clock, stopped: &'a (dyn Fn() -> bool + Sync)) -> Self {
        Self {
            ends_at: clock.now() + RUN,
            stopped,
            clock,
        }
    }

    /// Whether another customer may start.
    pub(crate) fn goes_on(&self) -> bool {
        !(self.stopped)() && !self.is_out_of_time()
    }

    pub(crate) fn is_out_of_time(&self) -> bool {
        self.clock.now() >= self.ends_at
    }
}

/// Keeps `failure` for the log while there is room.
pub(crate) fn keep_failure<E>(failures: &mut Vec<E>, failure: E) {
    if failures.len() < FAILURES_KEPT {
        failures.push(failure);
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::FixedClock;

    use super::*;

    #[test]
    fn a_run_goes_on_for_8_minutes_unless_it_is_stopped() {
        let clock = FixedClock::new(OffsetDateTime::UNIX_EPOCH);
        let run = JobRun::start(&clock, &|| false);
        let stopped = JobRun::start(&clock, &|| true);

        assert!(run.goes_on());
        assert!(!stopped.goes_on());
        clock.advance(RUN - Duration::nanoseconds(1));
        assert!(run.goes_on());
        clock.advance(Duration::nanoseconds(1));
        assert!(!run.goes_on());
    }

    #[test]
    fn the_first_10_failures_are_kept() {
        let mut failures = Vec::new();
        for failure in 0..12 {
            keep_failure(&mut failures, failure);
        }

        assert_eq!(failures, (0..10).collect::<Vec<_>>());
    }
}
