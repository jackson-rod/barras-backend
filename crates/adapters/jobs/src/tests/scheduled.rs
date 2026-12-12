//! A job on a schedule: each slot under the job's lock, recorded at its start and at its end.

use std::error::Error;
use std::time::Duration;

use time::macros::{datetime, time};

use super::fakes::*;
use crate::{RunEnd, Runner, RunnerError, Schedule};

const JOB: &str = "trm_daily";

#[tokio::test(start_paused = true)]
async fn a_job_runs_at_each_slot_under_its_lock_and_each_run_is_recorded() {
    let h = Harness::at(datetime!(2026-12-08 17:58:30 -5));
    let ten_seconds = Step::Work(Duration::from_secs(10), None);
    let job = h.job(JOB, Schedule::Every(MINUTE), [ten_seconds], SUCCEED);
    let runner = h.runner(&[&job]);
    let instance = runner.instance();
    let running = runner.start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    let first = datetime!(2026-12-08 17:59 -5);
    let first_ends = datetime!(2026-12-08 17:59:10 -5);
    let second = datetime!(2026-12-08 18:00 -5);
    assert_eq!(job.starts(), [first, second]);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, first),
            started(JOB, 1, first, first),
            finished(JOB, RunEnd::Succeeded, first_ends),
            released(JOB, first_ends),
            taken(JOB, second),
            started(JOB, 1, second, second),
            finished(JOB, RunEnd::Succeeded, second),
            released(JOB, second),
        ]
    );
    assert_eq!(h.fakes.instances(), [instance]);
}

#[tokio::test(start_paused = true)]
async fn a_slot_whose_lock_another_instance_holds_is_skipped_and_counted_but_not_recorded() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.hold_elsewhere(JOB);
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    h.fakes.let_go_elsewhere(JOB);
    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    let skipped = datetime!(2026-12-08 18:00 -5);
    let ran = datetime!(2026-12-08 18:01 -5);
    assert_eq!(job.starts(), [ran]);
    assert_eq!(
        h.fakes.events(),
        [
            busy(JOB, skipped),
            taken(JOB, ran),
            started(JOB, 1, ran, ran),
            finished(JOB, RunEnd::Succeeded, ran),
            released(JOB, ran),
        ]
    );
    assert_eq!(
        h.samples("ingest_job_skipped_total"),
        [r#"ingest_job_skipped_total{job="trm_daily"} 1"#]
    );
}

#[tokio::test(start_paused = true)]
async fn a_slot_that_another_instance_ran_before_the_lock_was_taken_is_skipped_and_counted() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.slow_lock(Duration::from_secs(1));
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    // While the lock answers, another instance's run of the slot succeeds and lets the lock go.
    let slot = datetime!(2026-12-08 18:00 -5);
    h.until(datetime!(2026-12-08 18:00:00.5 -5)).await;
    h.fakes.succeeded(JOB, slot);
    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    let answered = datetime!(2026-12-08 18:00:01 -5);
    let next = datetime!(2026-12-08 18:01 -5);
    let next_answered = datetime!(2026-12-08 18:01:01 -5);
    assert_eq!(job.starts(), [next_answered]);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, answered),
            released(JOB, answered),
            taken(JOB, next_answered),
            started(JOB, 1, next, next_answered),
            finished(JOB, RunEnd::Succeeded, next_answered),
            released(JOB, next_answered),
        ]
    );
    assert_eq!(
        h.samples("ingest_job_skipped_total"),
        [r#"ingest_job_skipped_total{job="trm_daily"} 1"#]
    );
}

#[tokio::test(start_paused = true)]
async fn a_slot_whose_last_success_cannot_be_read_once_the_lock_is_taken_still_runs() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.fail(Call::LastSuccess);
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    let ran = datetime!(2026-12-08 18:00 -5);
    assert_eq!(job.starts(), [ran]);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, ran),
            started(JOB, 1, ran, ran),
            finished(JOB, RunEnd::Succeeded, ran),
            released(JOB, ran),
        ]
    );
    assert_eq!(
        h.samples("ingest_job_skipped_total"),
        [r#"ingest_job_skipped_total{job="trm_daily"} 0"#]
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_that_fails_is_recorded_with_its_code() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(
        JOB,
        Schedule::Every(MINUTE),
        [fail("SOURCE_UNAVAILABLE")],
        SUCCEED,
    );
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    let failed = datetime!(2026-12-08 18:00 -5);
    let next = datetime!(2026-12-08 18:01 -5);
    let failure = RunEnd::Failed {
        code: "SOURCE_UNAVAILABLE",
    };
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, failed),
            started(JOB, 1, failed, failed),
            finished(JOB, failure, failed),
            released(JOB, failed),
            taken(JOB, next),
            started(JOB, 1, next, next),
            finished(JOB, RunEnd::Succeeded, next),
            released(JOB, next),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_that_panics_is_recorded_as_failed_and_its_job_keeps_its_schedule() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(JOB, Schedule::Every(MINUTE), [Step::Panic], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    let panicked = datetime!(2026-12-08 18:00 -5);
    let next = datetime!(2026-12-08 18:01 -5);
    let failure = RunEnd::Failed {
        code: "JOB_PANICKED",
    };
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, panicked),
            started(JOB, 1, panicked, panicked),
            finished(JOB, failure, panicked),
            released(JOB, panicked),
            taken(JOB, next),
            started(JOB, 1, next, next),
            finished(JOB, RunEnd::Succeeded, next),
            released(JOB, next),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_that_outlasts_its_next_slots_is_followed_by_the_first_slot_after_its_end() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let long = Step::Work(Duration::from_secs(150), None);
    let job = h.job(JOB, Schedule::Every(MINUTE), [long], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:03:30 -5)).await;
    running.shutdown().await;

    assert_eq!(
        job.starts(),
        [
            datetime!(2026-12-08 18:00 -5),
            datetime!(2026-12-08 18:03 -5)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn each_job_keeps_its_own_schedule() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let long = Step::Work(Duration::from_secs(150), None);
    let slow = h.job("ipc_monthly", Schedule::Every(MINUTE), [long], SUCCEED);
    let quick = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&slow, &quick]).start();

    h.until(datetime!(2026-12-08 18:02:30 -5)).await;
    running.shutdown().await;

    assert_eq!(slow.starts(), [datetime!(2026-12-08 18:00 -5)]);
    assert_eq!(
        quick.starts(),
        [
            datetime!(2026-12-08 18:00 -5),
            datetime!(2026-12-08 18:01 -5),
            datetime!(2026-12-08 18:02 -5),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_slot_whose_lock_cannot_be_taken_does_not_run() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.fail(Call::TryLock);
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    h.fakes.heal(Call::TryLock);
    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    let ran = datetime!(2026-12-08 18:01 -5);
    assert_eq!(job.starts(), [ran]);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, ran),
            started(JOB, 1, ran, ran),
            finished(JOB, RunEnd::Succeeded, ran),
            released(JOB, ran),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_whose_start_cannot_be_recorded_does_not_run_and_its_lock_is_released() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.fail(Call::Start);
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    h.fakes.heal(Call::Start);
    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    let refused = datetime!(2026-12-08 18:00 -5);
    let ran = datetime!(2026-12-08 18:01 -5);
    assert_eq!(job.starts(), [ran]);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, refused),
            released(JOB, refused),
            taken(JOB, ran),
            started(JOB, 1, ran, ran),
            finished(JOB, RunEnd::Succeeded, ran),
            released(JOB, ran),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_whose_end_cannot_be_recorded_is_still_counted_and_its_lock_released() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.fail(Call::Finish);
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    let ran = datetime!(2026-12-08 18:00 -5);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, ran),
            started(JOB, 1, ran, ran),
            released(JOB, ran)
        ]
    );
    assert!(
        h.samples("ingest_job_runs_total").contains(
            &r#"ingest_job_runs_total{job="trm_daily",outcome="succeeded"} 1"#.to_owned()
        )
    );
}

#[tokio::test(start_paused = true)]
async fn a_lock_whose_release_fails_does_not_stop_its_job() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.fail(Call::Release);
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    assert_eq!(
        job.starts(),
        [
            datetime!(2026-12-08 18:00 -5),
            datetime!(2026-12-08 18:01 -5)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_release_that_never_answers_is_given_up_and_its_job_keeps_its_schedule() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    h.fakes.hang_release();
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    let (first, second) = (
        datetime!(2026-12-08 18:00 -5),
        datetime!(2026-12-08 18:01 -5),
    );
    assert_eq!(job.starts(), [first, second]);
    // No release answered: each lock went with the release the runner gave up.
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, first),
            started(JOB, 1, first, first),
            finished(JOB, RunEnd::Succeeded, first),
            taken(JOB, second),
            started(JOB, 1, second, second),
            finished(JOB, RunEnd::Succeeded, second),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn after_shutdown_no_slot_runs() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;
    h.until(datetime!(2026-12-08 18:05:30 -5)).await;

    assert_eq!(job.starts(), [datetime!(2026-12-08 18:00 -5)]);
}

#[tokio::test(start_paused = true)]
async fn shutdown_cancels_the_run_in_progress_and_returns_once_it_ended() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let job = h.job(
        JOB,
        Schedule::Every(MINUTE),
        [Step::UntilCancelled(None)],
        SUCCEED,
    );
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:00:30 -5)).await;
    running.shutdown().await;

    let slot = datetime!(2026-12-08 18:00 -5);
    let stopped = datetime!(2026-12-08 18:00:30 -5);
    assert_eq!(h.now(), stopped);
    assert_eq!(
        h.fakes.events(),
        [
            taken(JOB, slot),
            started(JOB, 1, slot, slot),
            finished(JOB, RunEnd::Succeeded, stopped),
            released(JOB, stopped),
        ]
    );
}

#[test]
fn a_new_runner_shows_each_series_of_its_jobs_at_zero() {
    let h = Harness::at(datetime!(2026-12-08 18:00 -5));
    let _runner = h.runner(&[&h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED)]);

    assert_eq!(
        h.samples("ingest_job_runs_total"),
        [
            r#"ingest_job_runs_total{job="trm_daily",outcome="failed"} 0"#,
            r#"ingest_job_runs_total{job="trm_daily",outcome="interrupted"} 0"#,
            r#"ingest_job_runs_total{job="trm_daily",outcome="succeeded"} 0"#,
        ]
    );
    assert_eq!(
        h.samples("ingest_job_skipped_total"),
        [r#"ingest_job_skipped_total{job="trm_daily"} 0"#]
    );
    assert_eq!(
        h.samples("ingest_job_run_seconds_count"),
        [r#"ingest_job_run_seconds_count{job="trm_daily"} 0"#]
    );
    assert!(
        h.samples("ingest_job_last_success_timestamp_seconds")
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn each_run_is_counted_by_its_outcome_and_timed_and_a_success_moves_the_last_one() {
    let h = Harness::at(datetime!(2026-12-08 17:59:30 -5));
    let steps = [
        Step::Work(Duration::from_secs(2), None),
        Step::Work(Duration::from_secs(1), Some("SOURCE_UNAVAILABLE")),
    ];
    let job = h.job(JOB, Schedule::Every(MINUTE), steps, SUCCEED);
    let running = h.runner(&[&job]).start();

    h.until(datetime!(2026-12-08 18:01:30 -5)).await;
    running.shutdown().await;

    assert_eq!(
        h.samples("ingest_job_runs_total"),
        [
            r#"ingest_job_runs_total{job="trm_daily",outcome="failed"} 1"#,
            r#"ingest_job_runs_total{job="trm_daily",outcome="interrupted"} 0"#,
            r#"ingest_job_runs_total{job="trm_daily",outcome="succeeded"} 1"#,
        ]
    );
    assert_eq!(
        h.samples("ingest_job_run_seconds_sum"),
        [r#"ingest_job_run_seconds_sum{job="trm_daily"} 3"#]
    );
    assert_eq!(
        h.samples("ingest_job_run_seconds_count"),
        [r#"ingest_job_run_seconds_count{job="trm_daily"} 2"#]
    );
    // 18:00 in Bogotá on 2026-12-08, the slot of the run that succeeded.
    assert_eq!(
        h.samples("ingest_job_last_success_timestamp_seconds"),
        [r#"ingest_job_last_success_timestamp_seconds{job="trm_daily"} 1796770800"#]
    );
}

#[test]
fn a_job_whose_name_is_not_snake_case_is_refused() {
    let names = [
        "",
        "Trm",
        "trm-daily",
        "trm__daily",
        "_trm",
        "trm_",
        "9trm",
        "trm daily",
        "trm_é",
    ];
    for name in names {
        let h = Harness::at(datetime!(2026-12-08 18:00 -5));
        let job = h.job(name, Schedule::Every(MINUTE), [], SUCCEED);
        let refused = Runner::new(h.ports(), vec![job], Vec::new(), &h.registry);
        assert!(
            matches!(refused, Err(RunnerError::NotSnakeCase { job }) if job == name),
            "{name:?}"
        );
    }
}

#[test]
fn a_job_whose_name_is_snake_case_is_taken() {
    for name in ["trm", "trm_daily", "dane_ipc_2", "x1"] {
        let h = Harness::at(datetime!(2026-12-08 18:00 -5));
        let job = h.job(name, Schedule::Every(MINUTE), [], SUCCEED);
        assert!(
            Runner::new(h.ports(), vec![job], Vec::new(), &h.registry).is_ok(),
            "{name:?}"
        );
    }
}

#[test]
fn two_jobs_of_one_name_are_refused() {
    let h = Harness::at(datetime!(2026-12-08 18:00 -5));
    let jobs = vec![
        h.job(JOB, Schedule::Every(MINUTE), [], SUCCEED) as _,
        h.job(JOB, Schedule::Daily(time!(18:00)), [], SUCCEED) as _,
    ];

    let refused = Runner::new(h.ports(), jobs, Vec::new(), &h.registry);

    assert!(matches!(refused, Err(RunnerError::NameTaken { job: JOB })));
}

#[test]
fn a_job_whose_schedule_has_no_slot_is_refused() {
    let schedules = [
        Schedule::Every(Duration::ZERO),
        Schedule::Monthly(0, time!(06:00)),
        Schedule::Monthly(32, time!(06:00)),
    ];
    for schedule in schedules {
        let h = Harness::at(datetime!(2026-12-08 18:00 -5));
        let job = h.job(JOB, schedule, [], SUCCEED);
        let refused = Runner::new(h.ports(), vec![job], Vec::new(), &h.registry);
        assert!(
            matches!(refused, Err(RunnerError::NoSlots { job: JOB })),
            "{schedule:?}"
        );
    }
}

#[test]
fn a_registry_that_holds_the_metrics_already_refuses_a_second_runner() {
    let h = Harness::at(datetime!(2026-12-08 18:00 -5));
    let _first = h.runner(&[]);

    let second = Runner::new(h.ports(), Vec::new(), Vec::new(), &h.registry);

    assert!(matches!(
        second,
        Err(RunnerError::Metrics(prometheus::Error::AlreadyReg))
    ));
}

#[test]
fn an_error_names_the_job_and_the_metrics_one_leaves_its_cause_to_its_source() {
    let cases = [
        (
            RunnerError::NotSnakeCase { job: "Trm" },
            "the job name `Trm` is not snake_case",
        ),
        (
            RunnerError::NameTaken { job: JOB },
            "two jobs are named `trm_daily`",
        ),
        (
            RunnerError::NoSlots { job: JOB },
            "the schedule of the job `trm_daily` has no slot",
        ),
    ];
    for (error, message) in cases {
        assert_eq!(error.to_string(), message);
        assert!(error.source().is_none());
    }

    let error = RunnerError::Metrics(prometheus::Error::AlreadyReg);
    assert_eq!(
        error.to_string(),
        "the metrics of the job runner could not be registered"
    );
    assert!(
        error
            .source()
            .unwrap()
            .downcast_ref::<prometheus::Error>()
            .is_some()
    );
}
