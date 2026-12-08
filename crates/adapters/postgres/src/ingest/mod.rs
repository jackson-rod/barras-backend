//! What barras-ingest's runner keeps in Postgres: the record of each run of a job, in
//! `barras.ingest_runs` ([`IngestRuns`]).

mod runs;

pub use runs::{IngestRun, IngestRuns, IngestRunsError, NewRun, RunEnd, RunState};
