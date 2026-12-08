//! What the runner runs: a job, at each slot of its schedule, and a feed, which runs until it
//! fails or is cancelled.

use std::error::Error;
use std::fmt;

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

    /// Does the work of one run. The runner cancels `cancel` when it shuts down.
    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError>;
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
}
