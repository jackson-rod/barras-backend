//! The runs of barras-ingest's jobs, in `barras.ingest_runs`, and the mapper between a run and
//! its row.

use std::fmt;
use std::time::Duration;

use sqlx::postgres::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{DatabaseUnavailable, Pools};

/// The outcomes of the table's CHECK, as the mapper writes and reads them.
const RUNNING: &str = "running";
const SUCCEEDED: &str = "succeeded";
const FAILED: &str = "failed";
const INTERRUPTED: &str = "interrupted";

/// The repository of `barras.ingest_runs`, on the primary pool: barras-ingest's runner records
/// each run of a job when it starts and when it ends, reads a job's last success for the
/// catch-up check, and prunes the old runs (ADR-0013).
///
/// The times it writes are the caller's, so that one clock, the runner's, dates a run's slot,
/// start and end. Postgres keeps them to the microsecond.
///
/// Cloning shares the pool. Like the pools, it has no `Debug`.
#[derive(Clone)]
pub struct IngestRuns {
    pool: PgPool,
}

impl IngestRuns {
    /// The repository on the primary pool of `pools`, which takes every write (ADR-0007).
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }

    /// Records the start of `run`, as `running`, and returns its id, a new UUID v7.
    pub async fn start(&self, run: &NewRun<'_>) -> Result<Uuid, IngestRunsError> {
        let id = Uuid::now_v7();
        let row = IngestRunRow::from(IngestRun::started(id, run));
        sqlx::query!(
            "INSERT INTO barras.ingest_runs \
                 (id, job, attempt, slot, started_at, finished_at, outcome, error_code, instance) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            row.id,
            row.job,
            row.attempt,
            row.slot,
            row.started_at,
            row.finished_at,
            row.outcome,
            row.error_code,
            row.instance,
        )
        .execute(&self.pool)
        .await
        .map_err(database_failure)?;
        Ok(id)
    }

    /// Records that the run `id` ended at `finished_at`, as `end` says. Refused with
    /// [`IngestRunsError::NotRunning`] when that run is not running: its end is recorded
    /// already, it was pruned, or it never started.
    pub async fn finish(
        &self,
        id: Uuid,
        end: RunEnd,
        finished_at: OffsetDateTime,
    ) -> Result<(), IngestRunsError> {
        let (outcome, error_code, finished_at) = state_columns(RunState::Ended {
            at: finished_at,
            end,
        });
        let finished = sqlx::query!(
            "UPDATE barras.ingest_runs \
             SET finished_at = $2, outcome = $3, error_code = $4 \
             WHERE id = $1 AND outcome = 'running'",
            id,
            finished_at,
            outcome,
            error_code,
        )
        .execute(&self.pool)
        .await
        .map_err(database_failure)?;
        if finished.rows_affected() == 0 {
            return Err(IngestRunsError::NotRunning);
        }
        Ok(())
    }

    /// The last success of `job`: of its runs that succeeded, the one that started last.
    pub async fn last_success(&self, job: &str) -> Result<Option<IngestRun>, IngestRunsError> {
        let row = sqlx::query_as!(
            IngestRunRow,
            "SELECT id, job, attempt, slot, started_at, finished_at, outcome, error_code, instance \
             FROM barras.ingest_runs \
             WHERE job = $1 AND outcome = 'succeeded' \
             ORDER BY started_at DESC \
             LIMIT 1",
            job,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database_failure)?;
        row.map(IngestRun::try_from).transpose()
    }

    /// Deletes the runs that started more than `age` ago, ended or not, and returns how many.
    /// The age counts back from this machine's clock, which the runner's times come from too.
    pub async fn prune(&self, age: Duration) -> Result<u64, IngestRunsError> {
        let Some(cutoff) = cutoff(OffsetDateTime::now_utc(), age) else {
            // No run can have started before the first time a run's start can hold.
            return Ok(0);
        };
        let pruned = sqlx::query!(
            "DELETE FROM barras.ingest_runs WHERE started_at < $1",
            cutoff,
        )
        .execute(&self.pool)
        .await
        .map_err(database_failure)?;
        Ok(pruned.rows_affected())
    }
}

/// The time `age` before `now`, or `None` when that is before the first time an
/// `OffsetDateTime` holds.
fn cutoff(now: OffsetDateTime, age: Duration) -> Option<OffsetDateTime> {
    let age = time::Duration::try_from(age).ok()?;
    now.checked_sub(age)
}

fn database_failure(error: sqlx::Error) -> IngestRunsError {
    IngestRunsError::Database(DatabaseUnavailable::from(&error))
}

/// A run to record as it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewRun<'a> {
    /// The job's name: snake_case and stable, the name its lock and its metrics use too.
    pub job: &'a str,
    /// 1 for the first try of a slot: each retry is a run of its own.
    pub attempt: u8,
    /// The scheduled time the run serves.
    pub slot: OffsetDateTime,
    pub started_at: OffsetDateTime,
    /// The id the instance that runs it took at start.
    pub instance: Uuid,
}

/// A run as `barras.ingest_runs` records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestRun {
    pub id: Uuid,
    pub job: String,
    pub attempt: u8,
    pub slot: OffsetDateTime,
    pub started_at: OffsetDateTime,
    pub state: RunState,
    pub instance: Uuid,
}

impl IngestRun {
    /// The run that `new` describes, under the id `id`, as it starts.
    fn started(id: Uuid, new: &NewRun<'_>) -> Self {
        Self {
            id,
            job: new.job.to_owned(),
            attempt: new.attempt,
            slot: new.slot,
            started_at: new.started_at,
            state: RunState::Running,
            instance: new.instance,
        }
    }
}

/// Where a run stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunState {
    /// Its end is not recorded: it runs, or its instance died before it could record it.
    Running,
    /// It ended at `at`, as `end` says.
    Ended { at: OffsetDateTime, end: RunEnd },
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEnd {
    Succeeded,
    /// The job or its source failed, with this stable code: the job's or the provider's, never a
    /// message or a body, which could quote what a source sent.
    Failed {
        code: String,
    },
    /// The runner stopped it before it ended, as it does on shutdown.
    Interrupted,
}

/// A row of `barras.ingest_runs`, column for column.
#[derive(Debug, Clone, PartialEq, Eq)]
struct IngestRunRow {
    id: Uuid,
    job: String,
    attempt: i16,
    slot: OffsetDateTime,
    started_at: OffsetDateTime,
    finished_at: Option<OffsetDateTime>,
    outcome: String,
    error_code: Option<String>,
    instance: Uuid,
}

/// The mapper's way in: the row of a run.
impl From<IngestRun> for IngestRunRow {
    fn from(run: IngestRun) -> Self {
        let (outcome, error_code, finished_at) = state_columns(run.state);
        Self {
            id: run.id,
            job: run.job,
            attempt: i16::from(run.attempt),
            slot: run.slot,
            started_at: run.started_at,
            finished_at,
            outcome: outcome.to_owned(),
            error_code,
            instance: run.instance,
        }
    }
}

/// The `outcome`, `error_code` and `finished_at` of a run that stands at `state`.
fn state_columns(state: RunState) -> (&'static str, Option<String>, Option<OffsetDateTime>) {
    match state {
        RunState::Running => (RUNNING, None, None),
        RunState::Ended { at, end } => match end {
            RunEnd::Succeeded => (SUCCEEDED, None, Some(at)),
            RunEnd::Failed { code } => (FAILED, Some(code), Some(at)),
            RunEnd::Interrupted => (INTERRUPTED, None, Some(at)),
        },
    }
}

/// The mapper's way out: the run of a row. A row that breaks a rule of a run, which only one
/// written by hand can, is refused rather than read as something it does not say.
impl TryFrom<IngestRunRow> for IngestRun {
    type Error = IngestRunsError;

    fn try_from(row: IngestRunRow) -> Result<Self, Self::Error> {
        let id = row.id;
        let attempt = u8::try_from(row.attempt).map_err(|_| IngestRunsError::Unreadable { id })?;
        let state = match (row.outcome.as_str(), row.finished_at, row.error_code) {
            (RUNNING, None, None) => RunState::Running,
            (SUCCEEDED, Some(at), None) => RunState::Ended {
                at,
                end: RunEnd::Succeeded,
            },
            (FAILED, Some(at), Some(code)) => RunState::Ended {
                at,
                end: RunEnd::Failed { code },
            },
            (INTERRUPTED, Some(at), None) => RunState::Ended {
                at,
                end: RunEnd::Interrupted,
            },
            _ => return Err(IngestRunsError::Unreadable { id }),
        };
        Ok(Self {
            id,
            job: row.job,
            attempt,
            slot: row.slot,
            started_at: row.started_at,
            state,
            instance: row.instance,
        })
    }
}

/// Why a run could not be recorded or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestRunsError {
    /// The database could not be used, or refused the statement.
    Database(DatabaseUnavailable),
    /// The run whose end was to be recorded is not running: its end is recorded already, it was
    /// pruned, or it never started.
    NotRunning,
    /// The row of this run breaks a rule of a run, as an outcome that is not one of the four, or
    /// a failure without its code: only a row written by hand can.
    Unreadable { id: Uuid },
}

impl fmt::Display for IngestRunsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(cause) => write!(f, "cannot use barras.ingest_runs: {cause}"),
            Self::NotRunning => {
                f.write_str("the run is not running, so its end cannot be recorded")
            }
            Self::Unreadable { id } => {
                write!(
                    f,
                    "run {id} of barras.ingest_runs breaks the rules of a run"
                )
            }
        }
    }
}

impl std::error::Error for IngestRunsError {}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: Uuid = Uuid::from_u128(0x0193_d1c5_7b2e_7a40_8f3e_5c1d_2b4a_6e70);
    const INSTANCE: Uuid = Uuid::from_u128(0x0193_d1c5_7b2e_4a40_8f3e_5c1d_2b4a_6e71);

    fn at(unix_seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(unix_seconds).unwrap()
    }

    fn failure() -> RunEnd {
        RunEnd::Failed {
            code: "SOURCE_TIMEOUT".to_owned(),
        }
    }

    fn run_at(state: RunState) -> IngestRun {
        IngestRun {
            id: ID,
            job: "sample".to_owned(),
            attempt: 3,
            slot: at(1_000),
            started_at: at(1_060),
            state,
            instance: INSTANCE,
        }
    }

    fn ended(end: RunEnd) -> RunState {
        RunState::Ended { at: at(1_120), end }
    }

    fn every_state() -> [RunState; 4] {
        [
            RunState::Running,
            ended(RunEnd::Succeeded),
            ended(failure()),
            ended(RunEnd::Interrupted),
        ]
    }

    #[test]
    fn each_run_maps_to_its_row_and_back() {
        for state in every_state() {
            let run = run_at(state);

            assert_eq!(
                IngestRun::try_from(IngestRunRow::from(run.clone())),
                Ok(run)
            );
        }
    }

    #[test]
    fn a_row_holds_the_run_column_for_column() {
        assert_eq!(
            IngestRunRow::from(run_at(ended(failure()))),
            IngestRunRow {
                id: ID,
                job: "sample".to_owned(),
                attempt: 3,
                slot: at(1_000),
                started_at: at(1_060),
                finished_at: Some(at(1_120)),
                outcome: "failed".to_owned(),
                error_code: Some("SOURCE_TIMEOUT".to_owned()),
                instance: INSTANCE,
            }
        );
    }

    #[test]
    fn each_state_is_written_as_an_outcome_of_the_check_and_only_a_failure_with_a_code() {
        let columns = every_state().map(|state| {
            let row = IngestRunRow::from(run_at(state));
            (row.outcome, row.error_code, row.finished_at)
        });

        assert_eq!(
            columns,
            [
                ("running".to_owned(), None, None),
                ("succeeded".to_owned(), None, Some(at(1_120))),
                (
                    "failed".to_owned(),
                    Some("SOURCE_TIMEOUT".to_owned()),
                    Some(at(1_120))
                ),
                ("interrupted".to_owned(), None, Some(at(1_120))),
            ]
        );
    }

    #[test]
    fn a_new_run_starts_running_under_its_id() {
        let new = NewRun {
            job: "sample",
            attempt: 3,
            slot: at(1_000),
            started_at: at(1_060),
            instance: INSTANCE,
        };

        assert_eq!(IngestRun::started(ID, &new), run_at(RunState::Running));
    }

    #[test]
    fn a_row_that_breaks_a_rule_of_a_run_is_refused_with_its_id() {
        let succeeded = IngestRunRow::from(run_at(ended(RunEnd::Succeeded)));
        let running = IngestRunRow::from(run_at(RunState::Running));
        let broken = [
            IngestRunRow {
                outcome: "paused".to_owned(),
                ..succeeded.clone()
            },
            // An end without its time, and a time without an end.
            IngestRunRow {
                finished_at: None,
                ..succeeded.clone()
            },
            IngestRunRow {
                finished_at: Some(at(1_120)),
                ..running.clone()
            },
            // A code on what did not fail, and a failure without its code.
            IngestRunRow {
                error_code: Some("SOURCE_TIMEOUT".to_owned()),
                ..succeeded.clone()
            },
            IngestRunRow {
                error_code: Some("SOURCE_TIMEOUT".to_owned()),
                ..running
            },
            IngestRunRow {
                outcome: "failed".to_owned(),
                ..succeeded.clone()
            },
            // An attempt a run's cannot be.
            IngestRunRow {
                attempt: -1,
                ..succeeded.clone()
            },
            IngestRunRow {
                attempt: 256,
                ..succeeded
            },
        ];

        for row in broken {
            assert_eq!(
                IngestRun::try_from(row),
                Err(IngestRunsError::Unreadable { id: ID })
            );
        }
    }

    #[test]
    fn the_cutoff_is_the_age_before_now() {
        assert_eq!(
            cutoff(at(10_000), Duration::from_secs(1_000)),
            Some(at(9_000))
        );
        assert_eq!(cutoff(at(10_000), Duration::ZERO), Some(at(10_000)));
    }

    #[test]
    fn an_age_past_the_first_time_a_start_can_hold_has_no_cutoff() {
        // Longer than an `OffsetDateTime` counts back, and longer than a `time::Duration` holds.
        let forty_thousand_years = Duration::from_secs(40_000 * 366 * 24 * 60 * 60);

        assert_eq!(cutoff(at(10_000), forty_thousand_years), None);
        assert_eq!(cutoff(at(10_000), Duration::MAX), None);
    }

    #[test]
    fn each_error_is_a_fixed_sentence() {
        for (error, sentence) in [
            (
                IngestRunsError::Database(DatabaseUnavailable::Refused {
                    sqlstate: Some("23514".to_owned()),
                }),
                "cannot use barras.ingest_runs: the server refused it with SQLSTATE 23514",
            ),
            (
                IngestRunsError::NotRunning,
                "the run is not running, so its end cannot be recorded",
            ),
            (
                IngestRunsError::Unreadable { id: ID },
                "run 0193d1c5-7b2e-7a40-8f3e-5c1d2b4a6e70 of barras.ingest_runs breaks the rules of \
                 a run",
            ),
        ] {
            assert_eq!(error.to_string(), sentence);
        }
    }

    #[test]
    fn a_failure_of_the_driver_keeps_none_of_its_text() {
        let error = database_failure(sqlx::Error::Protocol(
            "password authentication failed for user secret-user".to_owned(),
        ));

        assert_eq!(
            error,
            IngestRunsError::Database(DatabaseUnavailable::ProtocolViolated)
        );
        assert!(!format!("{error} {error:?}").contains("secret-user"));
    }
}
