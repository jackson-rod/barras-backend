//! The ports the runner declares: each job's lock, and the record of its runs. `barras-ingest`
//! bridges them to the Postgres adapter, call for call, since adapters do not depend on each
//! other (spec §3.1).

use std::error::Error;
use std::fmt;

use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;

/// Each job's lock, which keeps the job on one instance at a time.
#[async_trait]
pub trait JobLock: Send + Sync {
    /// Takes the lock of `job` without waiting: `None` when another instance holds it.
    async fn try_lock(&self, job: &str) -> Result<Option<Box<dyn HeldLock>>, PortError>;
}

/// A job's lock that this instance holds until it releases it.
#[async_trait]
pub trait HeldLock: Send {
    /// Says whether the lock is still held. An error says it may not be: its session ended, as
    /// a restart of the database ends it, or the database did not answer. Then another instance
    /// may take it, and the run under it is to be given up.
    async fn check(&mut self) -> Result<(), PortError>;

    /// Lets the lock go, so that another instance may take it.
    async fn release(self: Box<Self>) -> Result<(), PortError>;
}

/// The record of the runs: one row each, each retry included.
#[async_trait]
pub trait RunLog: Send + Sync {
    /// Records that a run starts, and returns its id.
    async fn start(&self, run: &NewRun<'_>) -> Result<Uuid, PortError>;

    /// Records that the run `id` ended at `finished_at`, as `end` says.
    async fn finish(
        &self,
        id: Uuid,
        end: RunEnd,
        finished_at: OffsetDateTime,
    ) -> Result<(), PortError>;

    /// The slot of the last run of `job` that succeeded; `None` when none did.
    async fn last_success(&self, job: &str) -> Result<Option<OffsetDateTime>, PortError>;
}

/// A run to record as it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewRun<'a> {
    /// The job's name.
    pub job: &'a str,
    /// 1 for the first try of a slot: each retry is a run of its own.
    pub attempt: u8,
    /// The slot the run serves.
    pub slot: OffsetDateTime,
    pub started_at: OffsetDateTime,
    /// The id the runner took when it was built: one per instance.
    pub instance: Uuid,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    Succeeded,
    /// The job failed with this stable code, its [`JobError::code`](crate::JobError::code).
    Failed {
        code: &'static str,
    },
    /// The runner stopped it before it ended, as it does on shutdown.
    Interrupted,
}

/// A port could not do what it was asked. Its message is fixed; what lay behind it is its
/// [`source`](Error::source).
#[derive(Debug)]
pub struct PortError {
    source: Box<dyn Error + Send + Sync>,
}

impl PortError {
    /// The port failed because of `source`.
    pub fn new(source: impl Error + Send + Sync + 'static) -> Self {
        Self {
            source: Box::new(source),
        }
    }
}

impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a port of the job runner failed")
    }
}

impl Error for PortError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        let source: &(dyn Error + 'static) = &*self.source;
        Some(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct NoConnection;

    impl fmt::Display for NoConnection {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("no connection within 2 seconds")
        }
    }

    impl Error for NoConnection {}

    #[test]
    fn a_port_error_has_a_fixed_message_and_its_cause_as_its_source() {
        let error = PortError::new(NoConnection);

        assert_eq!(error.to_string(), "a port of the job runner failed");
        assert!(
            error
                .source()
                .unwrap()
                .downcast_ref::<NoConnection>()
                .is_some()
        );
    }
}
