//! The job runner of `barras-ingest`: a driving adapter that calls the work of each job on a
//! schedule, as the HTTP adapter calls a use case on a request (BAR-6 spec §3.1).
//!
//! [`Schedule`] says when a job runs: every interval, daily at a time or monthly on a day at a
//! time, read in Bogotá time ([`BOGOTA`]), which keeps no daylight saving time.

mod backoff;
mod feed;
mod job;
mod metrics;
mod ports;
mod runner;
mod schedule;
mod scheduled;

pub use job::{Feed, Job, JobError};
pub use ports::{HeldLock, JobLock, NewRun, PortError, RunEnd, RunLog};
pub use runner::{Ports, Runner, RunnerError, RunnerHandle};
pub use schedule::{BOGOTA, Schedule};

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

#[cfg(test)]
mod tests;
