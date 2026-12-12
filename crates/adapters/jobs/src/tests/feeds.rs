//! A feed: it runs under its lock until it fails or is cancelled, and reconnects after it ends.

use std::sync::Arc;
use std::time::Duration;

use time::OffsetDateTime;
use time::macros::datetime;

use super::fakes::*;
use crate::{Feed, Job, RunEnd, Runner, RunnerError, Schedule};

const FEED: &str = "quotes_feed";

const DROPPED: RunEnd = RunEnd::Failed {
    code: "STREAM_DROPPED",
};

fn seconds(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

/// The time `after` the start of every test, 18:00 in Bogotá.
fn at(after: Duration) -> OffsetDateTime {
    datetime!(2026-12-08 18:00 -5) + after
}

/// Each run that started: its attempt and its slot.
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
async fn a_feed_holds_its_lock_while_it_runs_and_reconnects_after_a_failure() {
    let h = Harness::at(at(Duration::ZERO));
    let drops = Step::Work(seconds(10), Some("STREAM_DROPPED"));
    let feed = h.feed(FEED, [drops], Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(at(seconds(30))).await;
    running.shutdown().await;

    let (start, dropped, again, stopped) = (
        at(Duration::ZERO),
        at(seconds(10)),
        at(seconds(11)),
        at(seconds(30)),
    );
    assert_eq!(
        h.fakes.events(),
        [
            taken(FEED, start),
            started(FEED, 1, start, start),
            finished(FEED, DROPPED, dropped),
            started(FEED, 2, again, again),
            finished(FEED, RunEnd::Succeeded, stopped),
            released(FEED, stopped),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn the_wait_before_a_reconnection_doubles_from_a_second_up_to_a_minute() {
    let h = Harness::at(at(Duration::ZERO));
    let feed = h.feed(FEED, [], fail("STREAM_DROPPED"));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(at(seconds(300))).await;
    running.shutdown().await;

    let starts = [0, 1, 3, 7, 15, 31, 63, 123, 183, 243].map(|after| at(seconds(after)));
    assert_eq!(feed.starts(), starts);
    let attempts: Vec<u8> = tries(&h.fakes.events())
        .into_iter()
        .map(|(attempt, _)| attempt)
        .collect();
    assert_eq!(attempts, (1..=10).collect::<Vec<u8>>());
    assert_eq!(
        h.uppers(),
        [1, 2, 4, 8, 16, 32, 60, 60, 60, 60].map(seconds)
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_that_stayed_up_a_minute_starts_the_count_of_reconnections_again() {
    let h = Harness::at(at(Duration::ZERO));
    let steps = [
        fail("STREAM_DROPPED"),
        fail("STREAM_DROPPED"),
        Step::Work(seconds(90), Some("STREAM_DROPPED")),
    ];
    let feed = h.feed(FEED, steps, Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(at(seconds(120))).await;
    running.shutdown().await;

    let starts = [0, 1, 3, 94].map(|after| at(seconds(after)));
    assert_eq!(feed.starts(), starts);
    assert_eq!(
        tries(&h.fakes.events()),
        [
            (1, starts[0]),
            (2, starts[1]),
            (3, starts[2]),
            (2, starts[3])
        ]
    );
    assert_eq!(h.uppers(), [1, 2, 1].map(seconds));
}

#[tokio::test(start_paused = true)]
async fn a_feed_whose_lock_another_instance_holds_keeps_trying_to_take_it() {
    let h = Harness::at(at(Duration::ZERO));
    h.fakes.hold_elsewhere(FEED);
    let feed = h.feed(FEED, [], Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(at(seconds(25))).await;
    h.fakes.let_go_elsewhere(FEED);
    h.until(at(seconds(45))).await;
    running.shutdown().await;

    let (taken_at, stopped) = (at(seconds(30)), at(seconds(45)));
    assert_eq!(
        h.fakes.events(),
        [
            busy(FEED, at(Duration::ZERO)),
            busy(FEED, at(seconds(10))),
            busy(FEED, at(seconds(20))),
            taken(FEED, taken_at),
            started(FEED, 1, taken_at, taken_at),
            finished(FEED, RunEnd::Succeeded, stopped),
            released(FEED, stopped),
        ]
    );
    assert_eq!(
        h.samples("ingest_job_skipped_total"),
        [r#"ingest_job_skipped_total{job="quotes_feed"} 3"#]
    );
}

#[tokio::test(start_paused = true)]
async fn a_feed_whose_lock_cannot_be_taken_keeps_trying_to_take_it() {
    let h = Harness::at(at(Duration::ZERO));
    h.fakes.fail(Call::TryLock);
    let feed = h.feed(FEED, [], Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(at(seconds(15))).await;
    h.fakes.heal(Call::TryLock);
    h.until(at(seconds(45))).await;
    running.shutdown().await;

    let (taken_at, stopped) = (at(seconds(20)), at(seconds(45)));
    assert_eq!(
        h.fakes.events(),
        [
            taken(FEED, taken_at),
            started(FEED, 1, taken_at, taken_at),
            finished(FEED, RunEnd::Succeeded, stopped),
            released(FEED, stopped),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_feed_whose_start_cannot_be_recorded_waits_and_tries_again_under_its_lock() {
    let h = Harness::at(at(Duration::ZERO));
    h.fakes.fail(Call::Start);
    let feed = h.feed(FEED, [], Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(at(Duration::from_millis(2_500))).await;
    h.fakes.heal(Call::Start);
    h.until(at(seconds(30))).await;
    running.shutdown().await;

    // Refused at once and after a second, it starts on the third try, two seconds later.
    let (start, ran, stopped) = (at(Duration::ZERO), at(seconds(3)), at(seconds(30)));
    assert_eq!(feed.starts(), [ran]);
    assert_eq!(
        h.fakes.events(),
        [
            taken(FEED, start),
            started(FEED, 3, ran, ran),
            finished(FEED, RunEnd::Succeeded, stopped),
            released(FEED, stopped),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_feed_is_said_to_be_connected_while_a_run_goes_on() {
    let h = Harness::at(at(Duration::ZERO));
    let drops = Step::Work(seconds(10), Some("STREAM_DROPPED"));
    let feed = h.feed(FEED, [drops], Step::UntilCancelled(None));
    let job = h.job("trm_daily", Schedule::Every(MINUTE), [], SUCCEED);
    let runner = h.runner_with_feeds(&[&job], &[&feed]);
    let connected = |value: u8| {
        [format!(
            r#"ingest_feed_connected{{job="quotes_feed"}} {value}"#
        )]
    };

    assert_eq!(h.samples("ingest_feed_connected"), connected(0));
    let running = runner.start();
    h.until(at(seconds(5))).await;
    assert_eq!(h.samples("ingest_feed_connected"), connected(1));
    h.until(at(Duration::from_millis(10_500))).await;
    assert_eq!(h.samples("ingest_feed_connected"), connected(0));
    h.until(at(seconds(20))).await;
    assert_eq!(h.samples("ingest_feed_connected"), connected(1));
    running.shutdown().await;
    assert_eq!(h.samples("ingest_feed_connected"), connected(0));
}

#[tokio::test(start_paused = true)]
async fn a_feed_whose_lock_was_lost_is_stopped_at_the_next_check_and_takes_its_lock_again() {
    let h = Harness::at(at(Duration::ZERO));
    let feed = h.feed(FEED, [], Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(at(seconds(25))).await;
    h.fakes.lose(FEED);
    h.until(at(seconds(45))).await;
    running.shutdown().await;

    // Checked every 10 seconds: fine at 10 and 20, lost at 30.
    let (start, lost, stopped) = (at(Duration::ZERO), at(seconds(30)), at(seconds(45)));
    assert_eq!(
        h.fakes.events(),
        [
            taken(FEED, start),
            started(FEED, 1, start, start),
            finished(FEED, RunEnd::Interrupted, lost),
            taken(FEED, lost),
            started(FEED, 1, lost, lost),
            finished(FEED, RunEnd::Succeeded, stopped),
            released(FEED, stopped),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_feed_deaf_to_its_cancellation_is_aborted_2_seconds_after_its_lock_was_found_lost() {
    let h = Harness::at(at(Duration::ZERO));
    let feed = h.feed(FEED, [Step::Forever], Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(at(seconds(25))).await;
    h.fakes.lose(FEED);
    h.until(at(seconds(45))).await;
    running.shutdown().await;

    let (start, aborted, stopped) = (at(Duration::ZERO), at(seconds(32)), at(seconds(45)));
    assert_eq!(
        h.fakes.events(),
        [
            taken(FEED, start),
            started(FEED, 1, start, start),
            finished(FEED, RunEnd::Interrupted, aborted),
            taken(FEED, aborted),
            started(FEED, 1, aborted, aborted),
            finished(FEED, RunEnd::Succeeded, stopped),
            released(FEED, stopped),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_feed_whose_lock_was_lost_while_it_waited_to_reconnect_takes_its_lock_again_first() {
    let h = Harness::at(at(Duration::ZERO));
    let drops = Step::Work(seconds(10), Some("STREAM_DROPPED"));
    let feed = h.feed(FEED, [drops], Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    // The run drops at 10 seconds, and the next would start a second later.
    h.until(at(Duration::from_millis(10_500))).await;
    h.fakes.lose(FEED);
    h.until(at(seconds(30))).await;
    running.shutdown().await;

    let (start, dropped, again, stopped) = (
        at(Duration::ZERO),
        at(seconds(10)),
        at(seconds(11)),
        at(seconds(30)),
    );
    assert_eq!(
        h.fakes.events(),
        [
            taken(FEED, start),
            started(FEED, 1, start, start),
            finished(FEED, DROPPED, dropped),
            taken(FEED, again),
            started(FEED, 1, again, again),
            finished(FEED, RunEnd::Succeeded, stopped),
            released(FEED, stopped),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn shutdown_stops_a_feed_that_waits_for_its_lock() {
    let h = Harness::at(at(Duration::ZERO));
    h.fakes.hold_elsewhere(FEED);
    let feed = h.feed(FEED, [], Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    h.until(at(seconds(5))).await;
    running.shutdown().await;

    assert_eq!(h.now(), at(seconds(5)));
    assert_eq!(h.fakes.events(), [busy(FEED, at(Duration::ZERO))]);
}

#[tokio::test(start_paused = true)]
async fn shutdown_stops_a_feed_that_waits_to_reconnect_and_releases_its_lock() {
    let h = Harness::at(at(Duration::ZERO));
    let steps = [fail("STREAM_DROPPED"), fail("STREAM_DROPPED")];
    let feed = h.feed(FEED, steps, Step::UntilCancelled(None));
    let running = h.runner_with_feeds(&[], &[&feed]).start();

    // The second run fails at a second, and the third would start two seconds later.
    h.until(at(Duration::from_millis(2_500))).await;
    running.shutdown().await;

    let stopped = at(Duration::from_millis(2_500));
    assert_eq!(h.now(), stopped);
    assert_eq!(feed.starts().len(), 2);
    assert_eq!(h.fakes.events().last(), Some(&released(FEED, stopped)));
}

#[test]
fn a_feed_whose_name_is_not_snake_case_is_refused() {
    let h = Harness::at(at(Duration::ZERO));
    let feed: Arc<dyn Feed> = h.feed("Quotes", [], SUCCEED);

    let refused = Runner::new(h.ports(), Vec::new(), vec![feed], &h.registry);

    assert!(matches!(
        refused,
        Err(RunnerError::NotSnakeCase { job: "Quotes" })
    ));
}

#[test]
fn a_feed_may_not_take_the_name_of_a_job() {
    let h = Harness::at(at(Duration::ZERO));
    let job: Arc<dyn Job> = h.job(FEED, Schedule::Every(MINUTE), [], SUCCEED);
    let feed: Arc<dyn Feed> = h.feed(FEED, [], SUCCEED);

    let refused = Runner::new(h.ports(), vec![job], vec![feed], &h.registry);

    assert!(matches!(refused, Err(RunnerError::NameTaken { job: FEED })));
}
