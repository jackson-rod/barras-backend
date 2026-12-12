//! The lock that lets one instance at a time run a job: a session-level advisory lock of
//! Postgres, held on a connection of its own for the whole run.

use std::fmt;
use std::future::Future;

use sqlx::Connection;
use sqlx::postgres::{PgConnection, PgPool};

use crate::unavailable::ANSWER_TIMEOUT;
use crate::{DatabaseUnavailable, Pools};

/// The first key of every job's lock in `pg_try_advisory_lock(int4, int4)`: `BARR` in ASCII, so
/// that a job's lock never meets another lock of ours of the two-key form. sqlx's migration lock
/// takes the one-key form, whose keys Postgres keeps apart from the two-key form's.
const NAMESPACE: i32 = 0x4241_5252;

/// Takes the locks of barras-ingest's jobs, so that one instance at a time runs each
/// (ADR-0013): a session-level advisory lock of Postgres in its two-key form, a fixed namespace
/// and the hash of the job's name, taken without waiting.
///
/// A lock lasts as long as the session that took it, so each is held on a connection of its own,
/// taken from the primary pool and detached from it at once, which the lock keeps for the run:
/// whatever ends that connection, the release, a drop, or the network, frees the lock, and no
/// connection ever goes back to the pool holding one. It counts no more against the pool's size,
/// so locks held by long runs never starve the pool. The server probes that connection's socket
/// once it is silent, so a holder that died without a word frees its lock within about 25
/// seconds ([`JobLock::keepalives`]).
///
/// Cloning shares the pool. Like the pools, it has no `Debug`.
#[derive(Clone)]
pub struct JobLocks {
    pool: PgPool,
}

impl JobLocks {
    /// The locks, taken through the primary pool of `pools`: a replica could not take a lock
    /// that the primary's sessions see.
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }

    /// Takes the lock of `job` without waiting: `None` when another session holds it, which
    /// another instance's run does, or another run of this one. Once it has its connection, it
    /// gives the server 2 seconds to answer, and drops the connection when it has not.
    pub async fn try_lock(&self, job: &str) -> Result<Option<JobLock>, JobLockError> {
        // Out of the pool before it asks: whatever stops this from here on, the drop of this
        // future included, closes the connection, and its session with any lock it took.
        let connection = self.pool.acquire().await.map_err(take_failure)?.detach();
        answered(ask(connection, job_key(job)))
            .await
            .map_err(JobLockError::Take)
    }
}

/// Asks for the lock of `key` on `connection`, which keeps it when it is taken.
async fn ask(
    mut connection: PgConnection,
    key: i32,
) -> Result<Option<JobLock>, DatabaseUnavailable> {
    // A holder that dies without a word, its machine gone or its network cut, sends no goodbye,
    // and with the system's defaults the server would keep its session, and the lock, for two
    // hours and more. With these, it probes the socket after 10 silent seconds, and ends the
    // session once 3 probes 5 seconds apart go unanswered: about 25 seconds.
    sqlx::query!("SET tcp_keepalives_idle = 10")
        .execute(&mut connection)
        .await
        .map_err(|error| DatabaseUnavailable::from(&error))?;
    sqlx::query!("SET tcp_keepalives_interval = 5")
        .execute(&mut connection)
        .await
        .map_err(|error| DatabaseUnavailable::from(&error))?;
    sqlx::query!("SET tcp_keepalives_count = 3")
        .execute(&mut connection)
        .await
        .map_err(|error| DatabaseUnavailable::from(&error))?;
    let taken = sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_lock($1, $2) AS "taken!""#,
        NAMESPACE,
        key,
    )
    .fetch_one(&mut connection)
    .await
    .map_err(|error| DatabaseUnavailable::from(&error))?;
    if !taken {
        // Its session holds nothing, and it cannot go back to the pool: the pool opens another
        // connection when one is needed.
        close(connection).await;
        return Ok(None);
    }
    Ok(Some(JobLock { connection, key }))
}

/// A job's lock, held by the session of the connection it keeps for the run. Dropped, it
/// closes that connection, and the server frees the lock once it reads the closed socket, a
/// moment later, or once its keepalives give up on a network that was cut.
pub struct JobLock {
    connection: PgConnection,
    key: i32,
}

impl JobLock {
    /// Releases the lock with `pg_advisory_unlock`, which frees it at once, then closes its
    /// connection, all within 2 seconds. An error says the unlock failed, as when the connection
    /// had broken, or that the server gave no answer in time, as when the network to it is cut:
    /// the connection is closed or dropped all the same, which frees the lock if its session
    /// still held it.
    pub async fn release(self) -> Result<(), JobLockError> {
        answered(self.unlock()).await.map_err(JobLockError::Release)
    }

    async fn unlock(mut self) -> Result<(), DatabaseUnavailable> {
        // `false` would say that the session no longer held the lock, as a release wants.
        sqlx::query_scalar!(
            r#"SELECT pg_advisory_unlock($1, $2) AS "released!""#,
            NAMESPACE,
            self.key,
        )
        .fetch_one(&mut self.connection)
        .await
        .map_err(|error| DatabaseUnavailable::from(&error))?;
        close(self.connection).await;
        Ok(())
    }

    /// Checks, within 2 seconds, that the session holding the lock is still there, with a round
    /// trip to the server. The lock is the session's: while the session lives it holds the lock,
    /// and once it has ended, as a restart or a failover of the server ends it, the lock is free
    /// for another instance, and the check fails.
    pub async fn check(&mut self) -> Result<(), JobLockError> {
        answered(async {
            self.connection
                .ping()
                .await
                .map_err(|error| DatabaseUnavailable::from(&error))
        })
        .await
        .map_err(JobLockError::Lost)
    }

    /// The TCP keepalives the server keeps on the lock's session, as it reads them back on it.
    /// Over a Unix socket, which needs none, Postgres reads each as 0.
    pub async fn keepalives(&mut self) -> Result<Keepalives, DatabaseUnavailable> {
        sqlx::query_as!(
            Keepalives,
            r#"SELECT current_setting('tcp_keepalives_idle')::int AS "idle_seconds!",
                      current_setting('tcp_keepalives_interval')::int AS "interval_seconds!",
                      current_setting('tcp_keepalives_count')::int AS "count!""#
        )
        .fetch_one(&mut self.connection)
        .await
        .map_err(|error| DatabaseUnavailable::from(&error))
    }
}

/// What `asking` answers, or `NoAnswerInTime` once the server has not answered within 2 seconds:
/// `asking` is then dropped, and with it the connection it holds, which ends its session.
async fn answered<T>(
    asking: impl Future<Output = Result<T, DatabaseUnavailable>>,
) -> Result<T, DatabaseUnavailable> {
    tokio::time::timeout(ANSWER_TIMEOUT, asking)
        .await
        .unwrap_or(Err(DatabaseUnavailable::NoAnswerInTime))
}

/// What the server keeps of the TCP keepalives of a session: when it probes a silent socket, and
/// when it gives up on one that does not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keepalives {
    /// The seconds of silence before the first probe.
    pub idle_seconds: i32,
    /// The seconds between two probes.
    pub interval_seconds: i32,
    /// The probes left unanswered before the server ends the session.
    pub count: i32,
}

/// Closes `connection` with a goodbye to the server. One that cannot is dropped instead, which
/// closes its socket: its session ends either way, and any lock with it.
async fn close(connection: PgConnection) {
    if let Err(error) = connection.close().await {
        tracing::warn!(
            error = %DatabaseUnavailable::from(&error),
            "a connection of a job's lock did not close cleanly"
        );
    }
}

fn take_failure(error: sqlx::Error) -> JobLockError {
    JobLockError::Take(DatabaseUnavailable::from(&error))
}

/// The second key of the lock of `job`: the 32-bit FNV-1a hash of its name, its bits read as an
/// `int4`. Every instance must find the same key for a job, whatever its build or its version
/// during a rolling deploy, so the algorithm is a fixed one written here, never `std`'s
/// hashers, whose algorithm may change from one release of Rust to the next. Two names of the
/// same hash would share a lock, and run one at a time.
fn job_key(job: &str) -> i32 {
    fnv1a(job.as_bytes()).cast_signed()
}

/// The 32-bit FNV-1a hash of `bytes`: each byte folded in by an exclusive or, then a product
/// by the FNV prime.
fn fnv1a(bytes: &[u8]) -> u32 {
    const OFFSET_BASIS: u32 = 0x811c_9dc5;
    const PRIME: u32 = 0x0100_0193;
    bytes.iter().fold(OFFSET_BASIS, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(PRIME)
    })
}

/// Why a job's lock could not be taken or released.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobLockError {
    /// The lock could not be asked for: no connection, no answer in time, or the server refused.
    /// It is not held.
    Take(DatabaseUnavailable),
    /// The unlock failed, as when the connection had broken, or had no answer in time. The
    /// connection is closed or dropped, which frees the lock if its session still held it.
    Release(DatabaseUnavailable),
    /// The check found the session of the lock ended, as when the connection had broken, or had
    /// no answer in time: the lock may be another instance's already.
    Lost(DatabaseUnavailable),
}

impl fmt::Display for JobLockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Take(cause) => write!(f, "cannot take the job's lock: {cause}"),
            Self::Release(cause) => write!(
                f,
                "cannot release the job's lock, which closing its connection frees: {cause}"
            ),
            Self::Lost(cause) => write!(
                f,
                "the job's lock may be lost, with the session that held it: {cause}"
            ),
        }
    }
}

impl std::error::Error for JobLockError {}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_hash_is_fnv_1a_of_32_bits() {
        // The reference vectors of the algorithm's authors.
        assert_eq!(fnv1a(b""), 0x811c_9dc5);
        assert_eq!(fnv1a(b"a"), 0xe40c_292c);
        assert_eq!(fnv1a(b"foobar"), 0xbf9c_f968);
    }

    #[test]
    fn a_jobs_key_is_the_hash_of_its_name_read_as_an_int4() {
        // Pinned: every instance must find these keys, whatever its version.
        assert_eq!(job_key("sample"), 0x96e3_82a7_u32.cast_signed());
        assert_eq!(job_key("trend_scores"), 0x0fe4_559a);
        assert_eq!(job_key("sample"), -1_763_474_777);
    }

    #[test]
    fn the_namespace_is_barr_in_ascii() {
        assert_eq!(NAMESPACE.to_be_bytes(), *b"BARR");
    }

    #[test]
    fn each_error_is_a_fixed_sentence() {
        for (error, sentence) in [
            (
                JobLockError::Take(DatabaseUnavailable::NoConnectionInTime),
                "cannot take the job's lock: no connection within 2 seconds",
            ),
            (
                JobLockError::Release(DatabaseUnavailable::ConnectionFailed(
                    std::io::ErrorKind::ConnectionReset,
                )),
                "cannot release the job's lock, which closing its connection frees: the \
                 connection failed: connection reset",
            ),
            (
                JobLockError::Release(DatabaseUnavailable::NoAnswerInTime),
                "cannot release the job's lock, which closing its connection frees: no answer \
                 within 2 seconds",
            ),
            (
                JobLockError::Lost(DatabaseUnavailable::NoAnswerInTime),
                "the job's lock may be lost, with the session that held it: no answer within 2 \
                 seconds",
            ),
        ] {
            assert_eq!(error.to_string(), sentence);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_for_the_server_is_given_up_after_2_seconds() {
        let began = tokio::time::Instant::now();

        let answer = answered(std::future::pending::<Result<(), DatabaseUnavailable>>()).await;

        assert_eq!(answer, Err(DatabaseUnavailable::NoAnswerInTime));
        assert_eq!(began.elapsed(), Duration::from_secs(2));
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_in_time_is_given_as_it_came() {
        let refused = DatabaseUnavailable::Refused { sqlstate: None };

        let answer = answered(std::future::ready(Err::<(), _>(refused.clone()))).await;

        assert_eq!(answer, Err(refused));
    }

    #[test]
    fn a_failure_of_the_driver_keeps_none_of_its_text() {
        let error = take_failure(sqlx::Error::Protocol(
            "password authentication failed for user secret-user".to_owned(),
        ));

        assert_eq!(
            error,
            JobLockError::Take(DatabaseUnavailable::ProtocolViolated)
        );
        assert!(!format!("{error} {error:?}").contains("secret-user"));
    }
}
