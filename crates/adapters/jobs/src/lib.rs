//! The job runner of `barras-ingest`: a driving adapter that calls the work of each job on a
//! schedule, as the HTTP adapter calls a use case on a request (BAR-6 spec §3.1). Its scheduler
//! is its own, small, on tokio, so that every rule is tested under tokio's paused clock (spec
//! §3.2).
//!
//! - [`Schedule`] says when a [`Job`] runs: every interval, daily at a time or monthly on a day at
//!   a time, read in Bogotá time ([`BOGOTA`]), which keeps no daylight saving time.
//! - The [`Runner`] runs each slot under the job's lock, taken without waiting: when another
//!   instance holds it, or has already run the slot to success, the slot is skipped and counted,
//!   not recorded. A failed run is retried in its slot, with full jitter, as the job's
//!   [`RetryPolicy`] says, and never waits longer than the job's interval;
//!   [`RetryPolicy::STANDARD`], from a minute and doubling up to an hour, for five tries in all,
//!   unless the job says otherwise. A calendar job whose last success is older than its latest
//!   slot runs that slot once at start. A try that reaches its job's deadline,
//!   [`STANDARD_DEADLINE`] of 10 minutes unless the job says otherwise, is cancelled, aborted 2
//!   seconds later if it has not ended, and recorded as failed with `JOB_TIMED_OUT`.
//! - A [`Feed`] runs until it fails or is cancelled, with no deadline, under a lock it holds the
//!   whole time, and reconnects after a wait of full jitter, from a second and doubling up to a
//!   minute. Its lock is checked every 10 seconds while it runs, and before each reconnection:
//!   once found lost, the run is cancelled, aborted 2 seconds later if it has not ended, recorded
//!   as interrupted, and the lock taken again. A feed that keeps its run while it connects to its
//!   source again waits by [`backoff()`], the same rule.
//! - Each run is a row of its own, recorded when it starts and when it ends, through
//!   [`RunLog`]; a failure keeps its [`JobError`]'s code alone, never a source's text.
//! - [`RunnerHandle::shutdown`] stops the scheduling and cancels the runs; one still going after
//!   the grace, 10 seconds unless the runner is given another, is recorded as interrupted and its
//!   lock released, within 2 seconds more at most. A release of a lock that gets no answer within
//!   3 seconds is given up, and the lock dropped.
//! - The metrics live in the registry the composition root hands in: `ingest_job_runs_total`,
//!   `ingest_job_run_seconds`, `ingest_job_skipped_total`,
//!   `ingest_job_last_success_timestamp_seconds` and `ingest_feed_connected`, each labelled with
//!   the job's name, and the first with its outcome too.
//!
//! The runner declares its ports, [`JobLock`], [`HeldLock`] and [`RunLog`], and reads the time
//! through the kernel's `Clock`; `barras-ingest` bridges the ports to the Postgres adapter, since adapters do
//! not depend on each other.

mod backoff;
mod feed;
mod job;
mod metrics;
mod ports;
mod runner;
mod schedule;
mod scheduled;

pub use backoff::backoff;
pub use barras_kernel::BOGOTA;
pub use job::{Feed, Job, JobError, RetryPolicy, STANDARD_DEADLINE};
pub use ports::{HeldLock, JobLock, NewRun, PortError, RunEnd, RunLog};
pub use runner::{Ports, Runner, RunnerError, RunnerHandle};
pub use schedule::Schedule;

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

#[cfg(test)]
mod tests;
