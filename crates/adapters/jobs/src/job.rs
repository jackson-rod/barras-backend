//! What the runner runs: a job, at each slot of its schedule, and a feed, which runs until it
//! fails or is cancelled.

use std::error::Error;
use std::fmt;
use std::num::NonZeroU8;
use std::time::Duration;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::schedule::Schedule;

/// Work the runner does at each slot of its schedule, on one instance at a time: before each run
/// it takes the job's lock, without waiting.
///
/// A run may still happen twice, since a lock is lost with its database connection and another
/// instance may then take it. So a job writes with upserts keyed by natural keys, and a run done
/// twice is harmless (spec §3.6).
#[async_trait]
pub trait Job: Send + Sync {
    /// The job's name: snake_case and stable, since it names the job's lock, its metrics and its
    /// runs.
    fn name(&self) -> &'static str;

    /// When the job runs.
    fn schedule(&self) -> Schedule;

    /// How a failed run is retried in its slot: [`RetryPolicy::STANDARD`] unless the job says
    /// otherwise.
    fn retry_policy(&self) -> RetryPolicy {
        RetryPolicy::STANDARD
    }

    /// How long a try of a slot may run: [`STANDARD_DEADLINE`] unless the job says otherwise.
    fn deadline(&self) -> Duration {
        STANDARD_DEADLINE
    }

    /// Does the work of one run. The runner cancels `cancel` when it shuts down, and when the run
    /// reaches the job's deadline.
    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError>;
}

/// How long a try of a job's slot may run, unless the job says otherwise: 10 minutes. A run that
/// hangs would otherwise hold its job's loop, and its lock, until the next restart.
pub const STANDARD_DEADLINE: Duration = Duration::from_secs(600);

/// How a job retries a failed run within its slot: after a wait of full jitter, whose upper
/// bound starts at the first retry's and doubles with each retry after, up to the longest retry's
/// and the job's interval, for at most the policy's tries in all. A retry that would start at the
/// next slot or after is left to that slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    first_retry: Duration,
    longest_retry: Duration,
    tries: NonZeroU8,
}

impl RetryPolicy {
    /// From a minute, doubling, up to an hour, for five tries in all (spec §4.1).
    pub const STANDARD: Self = Self::new(
        Duration::from_secs(60),
        Duration::from_secs(3_600),
        match NonZeroU8::new(5) {
            Some(tries) => tries,
            None => NonZeroU8::MIN,
        },
    );

    /// A policy whose first retry waits at most `first_retry`, whose retries never wait longer
    /// than `longest_retry`, and which tries a slot `tries` times at most, the first included.
    pub const fn new(first_retry: Duration, longest_retry: Duration, tries: NonZeroU8) -> Self {
        Self {
            first_retry,
            longest_retry,
            tries,
        }
    }

    /// The longest wait before the first retry of a slot.
    pub const fn first_retry(&self) -> Duration {
        self.first_retry
    }

    /// The longest wait before any retry of a slot.
    pub const fn longest_retry(&self) -> Duration {
        self.longest_retry
    }

    /// The tries of a slot, the first included.
    pub const fn tries(&self) -> NonZeroU8 {
        self.tries
    }
}

/// A job that runs until it fails or is cancelled, such as a stream of quotes: the runner holds
/// its lock the whole time, and starts it again when it ends. The same rule holds as for a
/// [`Job`]: a run done twice is harmless (spec §3.6).
#[async_trait]
pub trait Feed: Send + Sync {
    /// The feed's name: snake_case and stable, and no job's, since it names the feed's lock, its
    /// metrics and its runs.
    fn name(&self) -> &'static str;

    /// Runs until the feed fails, or until `cancel` is cancelled, which the runner does when it
    /// shuts down.
    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError>;
}

/// Why a run failed, as a stable `SCREAMING_SNAKE_CASE` code that the run's record keeps. Its
/// message names the code alone and never quotes the source, which only
/// [`source`](Error::source) gives, for the logs.
#[derive(Debug)]
pub struct JobError {
    code: &'static str,
    source: Option<Box<dyn Error + Send + Sync>>,
}

impl JobError {
    /// A failure with this code and nothing behind it.
    pub fn new(code: &'static str) -> Self {
        Self { code, source: None }
    }

    /// A failure with this code, caused by `source`.
    pub fn with_source(code: &'static str, source: impl Error + Send + Sync + 'static) -> Self {
        Self {
            code,
            source: Some(Box::new(source)),
        }
    }

    /// The failure's stable code.
    pub fn code(&self) -> &'static str {
        self.code
    }
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the run failed with {}", self.code)
    }
}

impl Error for JobError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        let source: &(dyn Error + 'static) = self.source.as_deref()?;
        Some(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Refused;

    impl fmt::Display for Refused {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("the source answered 503 with a body that quotes the request")
        }
    }

    impl Error for Refused {}

    #[test]
    fn an_error_names_its_code_and_leaves_its_cause_to_its_source() {
        let error = JobError::with_source("SOURCE_UNAVAILABLE", Refused);

        assert_eq!(error.code(), "SOURCE_UNAVAILABLE");
        assert_eq!(error.to_string(), "the run failed with SOURCE_UNAVAILABLE");
        let cause = error.source().unwrap();
        assert!(cause.downcast_ref::<Refused>().is_some());
        assert!(!error.to_string().contains(&cause.to_string()), "{error}");
    }

    #[test]
    fn an_error_may_have_no_source() {
        let error = JobError::new("ROW_REFUSED");

        assert_eq!(error.code(), "ROW_REFUSED");
        assert!(error.source().is_none());
    }

    #[test]
    fn the_standard_policy_retries_from_a_minute_up_to_an_hour_for_five_tries_in_all() {
        let standard = RetryPolicy::STANDARD;

        assert_eq!(standard.first_retry(), Duration::from_secs(60));
        assert_eq!(standard.longest_retry(), Duration::from_secs(3_600));
        assert_eq!(standard.tries().get(), 5);
    }

    #[test]
    fn a_policy_keeps_what_it_was_given() {
        let tries = NonZeroU8::new(2).unwrap();
        let policy = RetryPolicy::new(Duration::from_millis(100), Duration::from_secs(4), tries);

        assert_eq!(policy.first_retry(), Duration::from_millis(100));
        assert_eq!(policy.longest_retry(), Duration::from_secs(4));
        assert_eq!(policy.tries(), tries);
    }

    #[test]
    fn a_job_that_names_no_policy_takes_the_standard_one() {
        struct Plain;

        #[async_trait]
        impl Job for Plain {
            fn name(&self) -> &'static str {
                "plain"
            }

            fn schedule(&self) -> Schedule {
                Schedule::Every(Duration::from_secs(60))
            }

            async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
                Ok(())
            }
        }

        assert_eq!(Plain.retry_policy(), RetryPolicy::STANDARD);
    }

    #[test]
    fn a_job_that_names_no_deadline_takes_the_standard_one_of_10_minutes() {
        struct Plain;

        #[async_trait]
        impl Job for Plain {
            fn name(&self) -> &'static str {
                "plain"
            }

            fn schedule(&self) -> Schedule {
                Schedule::Every(Duration::from_secs(60))
            }

            async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
                Ok(())
            }
        }

        assert_eq!(Plain.deadline(), STANDARD_DEADLINE);
        assert_eq!(STANDARD_DEADLINE, Duration::from_secs(600));
    }
}
