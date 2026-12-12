//! The shutdown: it stops scheduling, cancels the runs, and interrupts those still going after
//! the grace.

use std::time::Duration;

use time::macros::{datetime, time};

use super::fakes::*;
use crate::{RunEnd, Schedule};

const JOB: &str = "trm_daily";
const FEED: &str = "quotes_feed";

#[tokio::test(start_paused = true)]
async fn shutdown_returns_at_once_when_nothing_runs() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 17:59:40 -5)).await;
    running.shutdown().await;

    assert_eq!(h.now(), datetime!(2026-12-08 17:59:40 -5));
    assert!(h.fakes.events().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_run_that_ends_within_the_grace_ends_the_wait_for_it() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let five_seconds = Step::Work(Duration::from_secs(5), None);
    let job = h.job(JOB, Schedule::Every(MINUTE), [five_seconds], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:02 -5)).await;
    running.shutdown().await;

    let (slot, ended) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:00:05 -5),
    );
    assert_eq!(h.now(), ended);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, slot),
            started(JOB, 1, slot, slot),
            finished(JOB, RunEnd::Succeeded, ended),
            released(JOB, ended),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_that_fails_once_the_shutdown_cancelled_it_is_recorded_as_interrupted() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let cancelled = Step::UntilCancelled(Some("CANCELLED"));
    let job = h.job(JOB, Schedule::Every(MINUTE), [cancelled], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    let (slot, stopped) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:00:30 -5),
    );
    assert_eq!(job.starts(), [slot]);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, slot),
            started(JOB, 1, slot, slot),
            finished(JOB, RunEnd::Interrupted, stopped),
            released(JOB, stopped),
        ]
    );
    assert!(
        h.samples("ingest_job_runs_total").contains(
            &r#"ingest_job_runs_total{job="trm_daily",outcome="interrupted"} 1"#.to_owned()
        )
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_still_going_after_the_grace_is_recorded_as_interrupted_and_its_lock_released() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(JOB, Schedule::Every(MINUTE), [Step::Forever], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    // Ten seconds after the shutdown began.
    let (slot, interrupted) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:00:40 -5),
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
    assert!(
        h.samples("ingest_job_runs_total").contains(
            &r#"ingest_job_runs_total{job="trm_daily",outcome="interrupted"} 1"#.to_owned()
        )
    );
}

#[tokio::test(start_paused = true)]
async fn the_grace_can_be_set() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(JOB, Schedule::Every(MINUTE), [Step::Forever], SUCCEED);
    let running = h.runner(&[&job]).with_grace(Duration::from_secs(2)).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    let interrupted = datetime!(2026-12-08 18:00:32 -5);
    assert_eq!(h.now(), interrupted);
    assert_eq!(
        h.fakes.events()[2..],
        [
            finished(JOB, RunEnd::Interrupted, interrupted),
            released(JOB, interrupted),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_release_that_never_answers_within_the_grace_is_given_up_after_3_seconds() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.hang_release();
    let five_seconds = Step::Work(Duration::from_secs(5), None);
    let job = h.job(JOB, Schedule::Every(MINUTE), [five_seconds], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:02 -5)).await;
    running.shutdown().await;

    let (slot, ended) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:00:05 -5),
    );
    assert_eq!(h.now(), datetime!(2026-12-08 18:00:08 -5));
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, slot),
            started(JOB, 1, slot, slot),
            finished(JOB, RunEnd::Succeeded, ended),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn after_the_grace_the_shutdown_waits_2_seconds_at_most_for_the_interrupted_runs() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.hang_release();
    let job = h.job(JOB, Schedule::Every(MINUTE), [Step::Forever], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    // The grace's 10 seconds, then 2 for the interrupted run's record and its lock, whose
    // release never answers.
    let interrupted = datetime!(2026-12-08 18:00:40 -5);
    assert_eq!(h.now(), datetime!(2026-12-08 18:00:42 -5));
    assert_eq!(
        h.fakes.events()[2..],
        [finished(JOB, RunEnd::Interrupted, interrupted)]
    );
}

#[tokio::test(start_paused = true)]
async fn a_feed_still_running_after_the_grace_is_interrupted_and_its_lock_released() {
    let h = Harness::at(datetime!(2026-12-08 18:00 -5));
    let feed = h.feed(FEED, [], Step::Forever);
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    let (start, interrupted) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:00:40 -5),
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
    assert_eq!(
        h.samples("ingest_feed_connected"),
        [r#"ingest_feed_connected{job="quotes_feed"} 0"#]
    );
}

#[tokio::test(start_paused = true)]
async fn shutdown_stops_the_wait_for_a_retry() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    let job = h.job(
        JOB,
        Schedule::Daily(time!(18:00)),
        [],
        fail("SOURCE_UNAVAILABLE"),
    );
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;
    h.until(datetime!(2026-12-08 18:30 -5)).await;

    assert_eq!(job.starts(), [datetime!(2026-12-08 18:00 -5)]);
}

#[tokio::test(start_paused = true)]
async fn a_lock_taken_as_the_shutdown_began_is_released_without_a_run() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.slow_lock(Duration::from_secs(5));
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:02 -5)).await;
    running.shutdown().await;

    let answered = datetime!(2026-12-08 18:00:05 -5);
    assert!(job.starts().is_empty());
    assert_eq!(
        h.fakes.events(),
        [taken(JOB, answered), released(JOB, answered)]
    );
}

#[tokio::test(start_paused = true)]
async fn a_feed_lock_taken_as_the_shutdown_began_is_released_without_a_run() {
    let h = Harness::at(datetime!(2026-12-08 18:00 -5));
    h.fakes.slow_lock(Duration::from_secs(5));
    let feed = h.feed(FEED, [], Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(datetime!(2026-12-08 18:00:02 -5)).await;
    running.shutdown().await;

    let answered = datetime!(2026-12-08 18:00:05 -5);
    assert!(feed.starts().is_empty());
    assert_eq!(
        h.fakes.events(),
        [taken(FEED, answered), released(FEED, answered)]
    );
}
