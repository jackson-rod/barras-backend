//! A try of a job's slot reaches its deadline: it is cancelled, aborted 2 seconds later if it has
//! not ended, recorded as failed with `JOB_TIMED_OUT`, and its lock released.

use std::time::Duration;

use time::macros::datetime;

use super::fakes::*;
use crate::{RunEnd, Schedule};

const JOB: &str = "trm_daily";

const FEED: &str = "quotes_feed";

const TIMED_OUT: RunEnd = RunEnd::Failed {
    code: "JOB_TIMED_OUT",
};

#[tokio::test(start_paused = true)]
async fn a_run_that_ignores_its_cancellation_is_aborted_2_seconds_after_its_deadline_and_retried() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(JOB, Schedule::Every(MINUTE * 30), [Step::Forever], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:30:30 -5)).await;
    running.shutdown().await;

    // The standard deadline is 10 minutes, and the first retry waits a minute.
    let (slot, aborted, retried, next) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:10:02 -5),
        datetime!(2026-12-08 18:11:02 -5),
        datetime!(2026-12-08 18:30 -5),
    );
    assert_eq!(job.starts(), [slot, retried, next]);
    assert_eq!(job.ends(), [aborted, retried, next]);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, slot),
            started(JOB, 1, slot, slot),
            finished(JOB, TIMED_OUT, aborted),
            released(JOB, aborted),
            taken(JOB, retried),
            started(JOB, 2, slot, retried),
            finished(JOB, RunEnd::Succeeded, retried),
            released(JOB, retried),
            taken(JOB, next),
            started(JOB, 1, next, next),
            finished(JOB, RunEnd::Succeeded, next),
            released(JOB, next),
        ]
    );
    let runs = h.samples("ingest_job_runs_total");
    assert!(
        runs.contains(&r#"ingest_job_runs_total{job="trm_daily",outcome="failed"} 1"#.to_owned()),
        "{runs:?}"
    );
    assert!(
        runs.contains(
            &r#"ingest_job_runs_total{job="trm_daily",outcome="succeeded"} 2"#.to_owned()
        ),
        "{runs:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_that_ends_once_its_deadline_cancelled_it_is_still_recorded_as_timed_out() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let obeys = Step::UntilCancelled(None);
    let job = h.job(JOB, Schedule::Every(MINUTE * 30), [obeys], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:11:30 -5)).await;
    running.shutdown().await;

    let (slot, deadline, retried) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:10 -5),
        datetime!(2026-12-08 18:11 -5),
    );
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, slot),
            started(JOB, 1, slot, slot),
            finished(JOB, TIMED_OUT, deadline),
            released(JOB, deadline),
            taken(JOB, retried),
            started(JOB, 2, slot, retried),
            finished(JOB, RunEnd::Succeeded, retried),
            released(JOB, retried),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_job_with_its_own_deadline_is_cut_at_it() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let deadline = Duration::from_secs(30);
    let job = h.job_with_deadline(
        JOB,
        Schedule::Every(MINUTE),
        deadline,
        [Step::Forever],
        SUCCEED,
    );
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    // The retry, a minute after the abort, would reach the next slot, so it is left to it.
    let (slot, aborted, next) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:00:32 -5),
        datetime!(2026-12-08 18:01 -5),
    );
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, slot),
            started(JOB, 1, slot, slot),
            finished(JOB, TIMED_OUT, aborted),
            released(JOB, aborted),
            taken(JOB, next),
            started(JOB, 1, next, next),
            finished(JOB, RunEnd::Succeeded, next),
            released(JOB, next),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_the_shutdown_cancelled_before_its_deadline_is_still_interrupted() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(JOB, Schedule::Every(MINUTE * 30), [Step::Forever], SUCCEED);
    let running = h.runner(&[&job]).start();

    // The deadline, 18:10, falls within the 10 seconds of the grace.
    h.until(datetime!(2026-12-08 18:09:55 -5)).await;
    running.shutdown().await;

    let (slot, interrupted) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:10:05 -5),
    );
    assert_eq!(h.now(), interrupted);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, slot),
            started(JOB, 1, slot, slot),
            finished(JOB, RunEnd::Interrupted, interrupted),
            released(JOB, interrupted),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_feed_has_no_deadline() {
    let h = Harness::at(datetime!(2026-12-08 18:00 -5));
    let feed = h.feed(FEED, [], Step::Forever);
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(datetime!(2026-12-08 18:20 -5)).await;
    running.shutdown().await;

    let (start, interrupted) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:20:10 -5),
    );
    assert_eq!(
        h.fakes.events(),
        [
            taken(FEED, start),
            started(FEED, 1, start, start),
            finished(FEED, RunEnd::Interrupted, interrupted),
            released(FEED, interrupted),
        ]
    );
}
