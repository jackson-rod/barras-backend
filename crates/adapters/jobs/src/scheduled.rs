//! The task of a job on a schedule: it waits for each slot and runs it under the job's lock,
//! retrying a failed run within its slot.

use std::sync::Arc;
use std::time::Duration;

use time::OffsetDateTime;

use crate::backoff::longest_wait;
use crate::job::{Job, RetryPolicy};
use crate::metrics::JobMetrics;
use crate::runner::{Chain, Context, Tried, release};
use crate::schedule::Schedule;

/// Runs each slot of `job`'s schedule, one after another, until the runner stops. A slot that
/// comes while a run goes on is left out: the next run is the first slot after it ends. A
/// calendar job first catches up with its latest slot, when it is behind it.
pub(crate) async fn run(context: Arc<Context>, job: Arc<dyn Job>, metrics: JobMetrics) {
    let schedule = job.schedule();
    if !matches!(schedule, Schedule::Every(_)) {
        catch_up(&context, &job, &metrics).await;
    }
    while let Some(slot) = schedule.next_after(context.clock.now()) {
        if !context.sleep_until(slot).await {
            return;
        }
        run_slot(&context, &job, &metrics, slot).await;
    }
}

/// Runs the latest slot of a calendar job once, when the job's last success is older, so that a
/// deploy across the time of a slot does not skip it. A job on an interval needs none: its next
/// slot is never far.
async fn catch_up(context: &Context, job: &Arc<dyn Job>, metrics: &JobMetrics) {
    let name = job.name();
    let Some(latest) = job.schedule().latest_at_or_before(context.clock.now()) else {
        return;
    };
    let behind = match context.runs.last_success(name).await {
        Ok(Some(slot)) => {
            metrics.succeeded_at(slot);
            slot < latest
        }
        Ok(None) => true,
        Err(error) => {
            // Jobs are idempotent (spec §3.6): a run too many is harmless, a missed slot is not.
            tracing::warn!(
                job = name, error = %Chain(&error),
                "the last success of a job could not be read, so its latest slot runs"
            );
            true
        }
    };
    if behind {
        tracing::info!(job = name, slot = %latest, "a job catches up with its latest slot");
        run_slot(context, job, metrics, latest).await;
    }
}

/// Runs `slot`, and retries a failed try within the slot as the job's [`RetryPolicy`] says: after
/// a wait of full jitter, capped at the job's interval too, for at most the policy's tries in all.
/// A retry that would start at the next slot or after is left to that slot.
async fn run_slot(
    context: &Context,
    job: &Arc<dyn Job>,
    metrics: &JobMetrics,
    slot: OffsetDateTime,
) {
    let schedule = job.schedule();
    let policy = job.retry_policy();
    let tries = policy.tries().get();
    let next_slot = schedule.next_after(slot);
    for attempt in 1..=tries {
        match try_slot(context, job, metrics, slot, attempt).await {
            Tried::Succeeded | Tried::Interrupted | Tried::Skipped => return,
            Tried::Failed | Tried::NotRun => {}
        }
        if attempt == tries {
            tracing::warn!(job = job.name(), %slot, "every try of a slot failed");
            return;
        }
        let longest = longest_retry(schedule, policy);
        let upper = longest_wait(policy.first_retry(), u32::from(attempt), longest);
        let wait = context.jitter.draw(upper);
        let Some(retry_at) = later(context.clock.now(), wait) else {
            return;
        };
        if next_slot.is_some_and(|next| retry_at >= next) || !context.sleep_until(retry_at).await {
            return;
        }
    }
}

/// One try of `slot`, under the job's lock, taken without waiting; skipped when the slot has
/// succeeded already.
async fn try_slot(
    context: &Context,
    job: &Arc<dyn Job>,
    metrics: &JobMetrics,
    slot: OffsetDateTime,
    attempt: u8,
) -> Tried {
    let name = job.name();
    let lock = match context.locks.try_lock(name).await {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            metrics.skipped();
            tracing::info!(
                job = name, %slot, attempt,
                "a run was skipped: another instance holds the job's lock"
            );
            return Tried::Skipped;
        }
        Err(error) => {
            tracing::warn!(
                job = name, %slot, attempt, error = %Chain(&error),
                "the lock of a job could not be taken, so it did not run"
            );
            return Tried::NotRun;
        }
    };
    let tried = if context.stop.is_cancelled() {
        Tried::NotRun
    } else if succeeded_already(context, name, slot, attempt).await {
        metrics.skipped();
        Tried::Skipped
    } else {
        let job = Arc::clone(job);
        let spawn = move |cancel| tokio::spawn(async move { job.run(cancel).await });
        context
            // A slot's run is short, and its lock is not watched: jobs are idempotent.
            .run_recorded(
                name,
                metrics,
                Some(slot),
                attempt,
                spawn,
                std::future::pending(),
            )
            .await
    };
    release(name, lock).await;
    tried
}

/// Whether a run of `slot` has succeeded already: the lock keeps runs from overlapping, not
/// another instance from running the slot again once a run of it has ended. Read once the lock
/// is taken, when no other run of the job goes on.
async fn succeeded_already(
    context: &Context,
    name: &'static str,
    slot: OffsetDateTime,
    attempt: u8,
) -> bool {
    match context.runs.last_success(name).await {
        Ok(last) if last.is_some_and(|last| last >= slot) => {
            tracing::info!(
                job = name, %slot, attempt,
                "a run was skipped: its slot has succeeded already"
            );
            true
        }
        Ok(_) => false,
        Err(error) => {
            // Jobs are idempotent (spec §3.6): a run too many is harmless, a missed slot is not.
            tracing::warn!(
                job = name, %slot, attempt, error = %Chain(&error),
                "the last success of a job could not be read, so its slot runs"
            );
            false
        }
    }
}

/// The longest wait before a retry of a slot of `schedule`: the longest of `policy`, or the job's
/// interval when that is shorter.
fn longest_retry(schedule: Schedule, policy: RetryPolicy) -> Duration {
    match schedule {
        Schedule::Every(interval) => interval.min(policy.longest_retry()),
        Schedule::Daily(_) | Schedule::Monthly(..) => policy.longest_retry(),
    }
}

/// `by` after `at`; `None` past the end of the calendar.
fn later(at: OffsetDateTime, by: Duration) -> Option<OffsetDateTime> {
    at.checked_add(time::Duration::try_from(by).ok()?)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU8;

    use time::macros::{datetime, time};

    use super::*;

    #[test]
    fn a_retry_waits_at_most_the_longest_of_its_policy_or_the_interval_of_its_job_when_shorter() {
        let (second, minute, hour) = (
            Duration::from_secs(1),
            Duration::from_secs(60),
            Duration::from_secs(3_600),
        );
        let standard = RetryPolicy::STANDARD;
        let quick = RetryPolicy::new(second, second * 4, NonZeroU8::MIN);

        assert_eq!(
            longest_retry(Schedule::Every(minute * 3), standard),
            minute * 3
        );
        assert_eq!(longest_retry(Schedule::Every(minute * 120), standard), hour);
        assert_eq!(longest_retry(Schedule::Daily(time!(18:00)), standard), hour);
        assert_eq!(
            longest_retry(Schedule::Monthly(31, time!(06:00)), standard),
            hour
        );
        assert_eq!(
            longest_retry(Schedule::Every(second * 2), quick),
            second * 2
        );
        assert_eq!(longest_retry(Schedule::Every(minute), quick), second * 4);
        assert_eq!(
            longest_retry(Schedule::Daily(time!(18:00)), quick),
            second * 4
        );
    }

    #[test]
    fn a_wait_past_the_end_of_the_calendar_has_no_end() {
        let at = datetime!(2026-12-08 18:00 UTC);

        assert_eq!(
            later(at, Duration::from_secs(60)),
            Some(datetime!(2026-12-08 18:01 UTC))
        );
        assert_eq!(later(at, Duration::MAX), None);
    }
}
