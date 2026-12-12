//! A failed run retried in its slot, by the standard policy or the job's own, and a calendar job
//! that catches up with the slot it missed.

use std::num::NonZeroU8;
use std::time::Duration;

use time::OffsetDateTime;
use time::macros::{datetime, time};

use super::fakes::*;
use crate::{RetryPolicy, RunEnd, Schedule};

const JOB: &str = "trm_daily";

const SECOND: Duration = Duration::from_secs(1);

const SOURCE_DOWN: RunEnd = RunEnd::Failed {
    code: "SOURCE_UNAVAILABLE",
};

fn daily() -> Schedule {
    Schedule::Daily(time!(18:00))
}

/// The events of a try of `slot` that failed at `at`.
fn failed_try(attempt: u8, slot: OffsetDateTime, at: OffsetDateTime) -> [Event; 4] {
    [
        taken(JOB, at),
        started(JOB, attempt, slot, at),
        finished(JOB, SOURCE_DOWN, at),
        released(JOB, at),
    ]
}

/// The events of a try of `slot` that succeeded at `at`.
fn successful_try(attempt: u8, slot: OffsetDateTime, at: OffsetDateTime) -> [Event; 4] {
    [
        taken(JOB, at),
        started(JOB, attempt, slot, at),
        finished(JOB, RunEnd::Succeeded, at),
        released(JOB, at),
    ]
}

/// Each try that started: its attempt and its slot.
fn tries(events: &[Event]) -> Vec<(u8, OffsetDateTime)> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Started { attempt, slot, .. } => Some((*attempt, *slot)),
            _ => None,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_failed_run_is_retried_in_its_slot_from_a_minute_doubling_for_five_tries_in_all() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    let job = h.job(JOB, daily(), [], fail("SOURCE_UNAVAILABLE"));
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 19:00 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    let at = [
        slot,
        datetime!(2026-12-08 18:01 -5),
        datetime!(2026-12-08 18:03 -5),
        datetime!(2026-12-08 18:07 -5),
        datetime!(2026-12-08 18:15 -5),
    ];
    assert_eq!(job.starts(), at);
    let expected: Vec<Event> = (1..)
        .zip(at)
        .flat_map(|(attempt, at)| failed_try(attempt, slot, at))
        .collect();
    assert_eq!(h.fakes.events(), expected);
    assert_eq!(h.uppers(), [MINUTE, MINUTE * 2, MINUTE * 4, MINUTE * 8]);
}

#[tokio::test(start_paused = true)]
async fn the_retries_of_a_slot_stop_at_its_first_success() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    let steps = [fail("SOURCE_UNAVAILABLE"), fail("SOURCE_UNAVAILABLE")];
    let job = h.job(JOB, daily(), steps, SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 19:00 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    let second = datetime!(2026-12-08 18:01 -5);
    let third = datetime!(2026-12-08 18:03 -5);
    let expected: Vec<Event> = [
        failed_try(1, slot, slot),
        failed_try(2, slot, second),
        successful_try(3, slot, third),
    ]
    .concat();
    assert_eq!(h.fakes.events(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_retry_that_would_reach_the_next_slot_is_left_to_it() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(
        JOB,
        Schedule::Every(MINUTE * 5),
        [],
        fail("SOURCE_UNAVAILABLE"),
    );
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:09:30 -5)).await;
    running.shutdown().await;

    // The third retry of each slot would wait until four minutes after the third try.
    let (first, second) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:05 -5),
    );
    assert_eq!(
        job.starts(),
        [
            first,
            datetime!(2026-12-08 18:01 -5),
            datetime!(2026-12-08 18:03 -5),
            second,
            datetime!(2026-12-08 18:06 -5),
            datetime!(2026-12-08 18:08 -5),
        ]
    );
    assert_eq!(
        tries(&h.fakes.events()),
        [
            (1, first),
            (2, first),
            (3, first),
            (1, second),
            (2, second),
            (3, second)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn the_wait_before_a_retry_is_capped_at_the_interval_of_its_job() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.draw_the_shortest_waits();
    let job = h.job(
        JOB,
        Schedule::Every(MINUTE * 3),
        [],
        fail("SOURCE_UNAVAILABLE"),
    );
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    assert_eq!(job.starts(), [slot; 5]);
    assert_eq!(h.uppers(), [MINUTE, MINUTE * 2, MINUTE * 3, MINUTE * 3]);
}

#[tokio::test(start_paused = true)]
async fn a_job_with_its_own_policy_is_retried_after_the_waits_of_its_policy() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    let policy = RetryPolicy::new(SECOND, SECOND * 4, NonZeroU8::new(5).unwrap());
    let job = h.job_with_retries(JOB, daily(), policy, [], fail("SOURCE_UNAVAILABLE"));
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:01 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    assert_eq!(
        job.starts(),
        [
            slot,
            datetime!(2026-12-08 18:00:01 -5),
            datetime!(2026-12-08 18:00:03 -5),
            datetime!(2026-12-08 18:00:07 -5),
            datetime!(2026-12-08 18:00:11 -5),
        ]
    );
    assert_eq!(h.uppers(), [SECOND, SECOND * 2, SECOND * 4, SECOND * 4]);
}

#[tokio::test(start_paused = true)]
async fn a_job_with_its_own_policy_stops_after_the_tries_of_its_policy() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    let policy = RetryPolicy::new(SECOND, SECOND * 4, NonZeroU8::new(2).unwrap());
    let job = h.job_with_retries(JOB, daily(), policy, [], fail("SOURCE_UNAVAILABLE"));
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 19:00 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    let retried = datetime!(2026-12-08 18:00:01 -5);
    let expected: Vec<Event> = [failed_try(1, slot, slot), failed_try(2, slot, retried)].concat();
    assert_eq!(h.fakes.events(), expected);
    assert_eq!(h.uppers(), [SECOND]);
}

#[tokio::test(start_paused = true)]
async fn the_wait_of_a_job_with_its_own_policy_is_still_capped_at_its_interval() {
    let h = Harness::at(datetime!(2026-12-08 17:59:59 -5));
    h.draw_the_shortest_waits();
    let policy = RetryPolicy::new(SECOND, SECOND * 4, NonZeroU8::new(5).unwrap());
    let job = h.job_with_retries(
        JOB,
        Schedule::Every(SECOND * 2),
        policy,
        [],
        fail("SOURCE_UNAVAILABLE"),
    );
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:01 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    assert_eq!(job.starts(), [slot; 5]);
    assert_eq!(h.uppers(), [SECOND, SECOND * 2, SECOND * 2, SECOND * 2]);
}

#[tokio::test(start_paused = true)]
async fn a_retry_whose_lock_another_instance_took_ends_its_slot() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    let job = h.job(JOB, daily(), [fail("SOURCE_UNAVAILABLE")], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    h.fakes.hold_elsewhere(JOB);
    h.until(datetime!(2026-12-08 19:00 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    let expected: Vec<Event> = [
        failed_try(1, slot, slot).as_slice(),
        &[busy(JOB, datetime!(2026-12-08 18:01 -5))],
    ]
    .concat();
    assert_eq!(h.fakes.events(), expected);
    assert_eq!(
        h.samples("ingest_job_skipped_total"),
        [r#"ingest_job_skipped_total{job="trm_daily"} 1"#]
    );
}

#[tokio::test(start_paused = true)]
async fn a_try_whose_lock_cannot_be_taken_counts_as_a_try_and_is_retried() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    h.fakes.fail(Call::TryLock);
    let job = h.job(JOB, daily(), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    h.fakes.heal(Call::TryLock);
    h.until(datetime!(2026-12-08 19:00 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    let retried = datetime!(2026-12-08 18:01 -5);
    assert_eq!(h.fakes.events(), successful_try(2, slot, retried));
}

#[tokio::test(start_paused = true)]
async fn a_try_whose_start_cannot_be_recorded_counts_as_a_try_and_is_retried() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    h.fakes.fail(Call::Start);
    let job = h.job(JOB, daily(), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    h.fakes.heal(Call::Start);
    h.until(datetime!(2026-12-08 19:00 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    let retried = datetime!(2026-12-08 18:01 -5);
    let expected: Vec<Event> = [
        [taken(JOB, slot), released(JOB, slot)].as_slice(),
        &successful_try(2, slot, retried),
    ]
    .concat();
    assert_eq!(h.fakes.events(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_calendar_job_behind_its_latest_slot_runs_it_once_at_start() {
    let h = Harness::at(datetime!(2026-12-08 20:00 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    let job = h.job(JOB, daily(), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-09 18:00:30 -5)).await;
    running.shutdown().await;

    let start = datetime!(2026-12-08 20:00 -5);
    let missed = datetime!(2026-12-08 18:00 -5);
    let next = datetime!(2026-12-09 18:00 -5);
    assert_eq!(job.starts(), [start, next]);
    let expected: Vec<Event> = [
        successful_try(1, missed, start),
        successful_try(1, next, next),
    ]
    .concat();
    assert_eq!(h.fakes.events(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_calendar_job_whose_last_success_is_its_latest_slot_waits_for_the_next() {
    let h = Harness::at(datetime!(2026-12-08 20:00 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-08 18:00 -5));
    let job = h.job(JOB, daily(), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-09 18:00:30 -5)).await;
    running.shutdown().await;

    assert_eq!(job.starts(), [datetime!(2026-12-09 18:00 -5)]);
}

#[tokio::test(start_paused = true)]
async fn a_calendar_job_that_never_succeeded_runs_its_latest_slot_at_start() {
    let h = Harness::at(datetime!(2026-12-08 20:00 -5));
    let job = h.job(JOB, daily(), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 20:00:30 -5)).await;
    running.shutdown().await;

    let start = datetime!(2026-12-08 20:00 -5);
    let missed = datetime!(2026-12-08 18:00 -5);
    assert_eq!(h.fakes.events(), successful_try(1, missed, start));
}

#[tokio::test(start_paused = true)]
async fn a_monthly_job_catches_up_with_the_last_day_of_a_short_month() {
    let h = Harness::at(datetime!(2027-03-01 09:00 -5));
    h.fakes.succeeded(JOB, datetime!(2027-01-31 06:00 -5));
    let job = h.job(JOB, Schedule::Monthly(31, time!(06:00)), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2027-03-01 09:00:30 -5)).await;
    running.shutdown().await;

    let start = datetime!(2027-03-01 09:00 -5);
    let missed = datetime!(2027-02-28 06:00 -5);
    assert_eq!(h.fakes.events(), successful_try(1, missed, start));
}

#[tokio::test(start_paused = true)]
async fn a_job_on_an_interval_does_not_catch_up() {
    let h = Harness::at(datetime!(2026-12-08 18:30 -5));
    let job = h.job(JOB, Schedule::Every(MINUTE * 60), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:59:30 -5)).await;
    assert!(job.starts().is_empty());
    h.until(datetime!(2026-12-08 19:00:30 -5)).await;
    running.shutdown().await;

    assert_eq!(job.starts(), [datetime!(2026-12-08 19:00 -5)]);
}

#[tokio::test(start_paused = true)]
async fn a_calendar_job_whose_last_success_cannot_be_read_runs_its_latest_slot_at_start() {
    let h = Harness::at(datetime!(2026-12-08 20:00 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-08 18:00 -5));
    h.fakes.fail(Call::LastSuccess);
    let job = h.job(JOB, daily(), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 20:00:30 -5)).await;
    running.shutdown().await;

    let start = datetime!(2026-12-08 20:00 -5);
    let missed = datetime!(2026-12-08 18:00 -5);
    assert_eq!(h.fakes.events(), successful_try(1, missed, start));
}

#[tokio::test(start_paused = true)]
async fn a_catch_up_that_fails_is_retried_in_its_slot() {
    let h = Harness::at(datetime!(2026-12-08 20:00 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-07 18:00 -5));
    let job = h.job(JOB, daily(), [fail("SOURCE_UNAVAILABLE")], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 20:30 -5)).await;
    running.shutdown().await;

    let missed = datetime!(2026-12-08 18:00 -5);
    assert_eq!(
        job.starts(),
        [
            datetime!(2026-12-08 20:00 -5),
            datetime!(2026-12-08 20:01 -5)
        ]
    );
    assert_eq!(tries(&h.fakes.events()), [(1, missed), (2, missed)]);
}

#[tokio::test(start_paused = true)]
async fn the_last_success_read_at_start_is_the_time_of_the_last_success() {
    let h = Harness::at(datetime!(2026-12-08 20:00 -5));
    h.fakes.succeeded(JOB, datetime!(2026-12-08 18:00 -5));
    let job = h.job(JOB, daily(), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 20:00:30 -5)).await;
    running.shutdown().await;

    assert!(job.starts().is_empty());
    // 18:00 in Bogotá on 2026-12-08.
    assert_eq!(
        h.samples("ingest_job_last_success_timestamp_seconds"),
        [r#"ingest_job_last_success_timestamp_seconds{job="trm_daily"} 1796770800"#]
    );
}
