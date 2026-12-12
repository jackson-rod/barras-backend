//! What barras-ingest's runner keeps in Postgres: the record of each run of a job, in
//! `barras.ingest_runs` ([`IngestRuns`]), and the lock that lets one instance at a time run a
//! job ([`JobLocks`]).

mod locks;
mod runs;

pub use locks::{JobLock, JobLockError, JobLocks, Keepalives};
pub use runs::{IngestRun, IngestRuns, IngestRunsError, NewRun, RunEnd, RunState};
