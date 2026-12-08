//! The runner's metrics (spec §4.1), registered in the registry the composition root hands in:
//! nothing is global. Every label takes a value from code alone: a job's name or an outcome.

use std::time::Duration;

use prometheus::{
    GaugeVec, Histogram, HistogramOpts, HistogramVec, IntCounter, IntCounterVec, Opts, Registry,
};
use time::OffsetDateTime;

use crate::ports::RunEnd;

/// The edges of the histogram of the runs' durations, in seconds: from one call to a source to a
/// long backfill.
const DURATION_BUCKETS: [f64; 12] = [
    0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 300.0, 900.0, 3_600.0,
];

/// The families of the runner's metrics, registered once.
#[derive(Debug, Clone)]
pub(crate) struct Metrics {
    runs: IntCounterVec,
    durations: HistogramVec,
    skipped: IntCounterVec,
    last_success: GaugeVec,
}

impl Metrics {
    /// Registers the families in `registry`, which refuses a name it holds already.
    pub(crate) fn register(registry: &Registry) -> Result<Self, prometheus::Error> {
        let runs = IntCounterVec::new(
            Opts::new(
                "ingest_job_runs_total",
                "Runs of each job that ended, by outcome: succeeded, failed or interrupted.",
            ),
            &["job", "outcome"],
        )?;
        let durations = HistogramVec::new(
            HistogramOpts::new(
                "ingest_job_run_seconds",
                "Time from the start of each run of a job to its end, in seconds.",
            )
            .buckets(DURATION_BUCKETS.to_vec()),
            &["job"],
        )?;
        let skipped = IntCounterVec::new(
            Opts::new(
                "ingest_job_skipped_total",
                "Runs of each job skipped because another instance held the job's lock.",
            ),
            &["job"],
        )?;
        let last_success = GaugeVec::new(
            Opts::new(
                "ingest_job_last_success_timestamp_seconds",
                "The slot of the last run of each job that succeeded, in seconds since the Unix \
                 epoch.",
            ),
            &["job"],
        )?;
        registry.register(Box::new(runs.clone()))?;
        registry.register(Box::new(durations.clone()))?;
        registry.register(Box::new(skipped.clone()))?;
        registry.register(Box::new(last_success.clone()))?;
        Ok(Self {
            runs,
            durations,
            skipped,
            last_success,
        })
    }

    /// The metrics of the job `job`. Each of its series is made now, so that it reads zero until
    /// it moves; all but the time of its last success, which has no value until one is known.
    pub(crate) fn of(&self, job: &'static str) -> Result<JobMetrics, prometheus::Error> {
        Ok(JobMetrics {
            job,
            succeeded: self
                .runs
                .get_metric_with_label_values(&[job, "succeeded"])?,
            failed: self.runs.get_metric_with_label_values(&[job, "failed"])?,
            interrupted: self
                .runs
                .get_metric_with_label_values(&[job, "interrupted"])?,
            duration: self.durations.get_metric_with_label_values(&[job])?,
            skipped: self.skipped.get_metric_with_label_values(&[job])?,
            last_success: self.last_success.clone(),
        })
    }
}

/// The metrics of one job.
#[derive(Debug, Clone)]
pub(crate) struct JobMetrics {
    job: &'static str,
    succeeded: IntCounter,
    failed: IntCounter,
    interrupted: IntCounter,
    duration: Histogram,
    skipped: IntCounter,
    last_success: GaugeVec,
}

impl JobMetrics {
    /// Counts a run skipped because another instance held the job's lock.
    pub(crate) fn skipped(&self) {
        self.skipped.inc();
    }

    /// Counts and times a run that ended after `took`; a success also moves the time of the last
    /// success to its slot.
    pub(crate) fn ended(&self, end: RunEnd, took: Duration, slot: OffsetDateTime) {
        self.duration.observe(took.as_secs_f64());
        match end {
            RunEnd::Succeeded => {
                self.succeeded.inc();
                self.succeeded_at(slot);
            }
            RunEnd::Failed { .. } => self.failed.inc(),
            RunEnd::Interrupted => self.interrupted.inc(),
        }
    }

    /// Moves the time of the job's last success to `slot`.
    pub(crate) fn succeeded_at(&self, slot: OffsetDateTime) {
        match self.last_success.get_metric_with_label_values(&[self.job]) {
            Ok(gauge) => gauge.set(seconds_since_the_epoch(slot)),
            // Only a count of labels other than the family's fails, and the family has one.
            Err(error) => tracing::warn!(
                job = self.job,
                %error,
                "the time of a job's last success could not be recorded"
            ),
        }
    }
}

fn seconds_since_the_epoch(at: OffsetDateTime) -> f64 {
    // An f64 keeps the instant to well under a microsecond.
    at.unix_timestamp_nanos() as f64 / 1e9
}
