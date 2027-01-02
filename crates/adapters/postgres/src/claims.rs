//! The claims of the ids the app gives its records, in `barras.record_claims`: the first write of
//! each step that makes a record or deletes one, whichever module it is of (ADR-0056; BAR-116 plan
//! R1, R2, R7; BAR-51 plan R2).
//!
//! Every such step takes its locks in one order: the person, the claim, the lock that orders a
//! person's creates of accounts or of investments, or their goals, or what they have of Pro's
//! tracker, the record's row, the accounts by
//! id, then the category. A contribution to a goal takes the goal's row as its own, then the
//! investments by id, then the accounts. A record that starts a repetition takes the lock that counts
//! those last, once it has its category. A step with several ids claims them from the lowest. A
//! deletion takes its claim there too, though it only marks it: taken last, it would wait, its
//! accounts held, for a try at the same id that waits for them.

#[cfg(any(test, feature = "testing"))]
mod steps;

use std::fmt;

use barras_kernel::UserId;
use barras_kernel::claim::{self, Claim, ClaimError, Content, RecordKind};
use barras_kernel::fixed_code::FixedCode;
use sqlx::{PgConnection, PgPool, Postgres};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::DatabaseUnavailable;
use crate::person_lock::step_holding;

#[cfg(any(test, feature = "testing"))]
pub use steps::ClaimSteps;

/// The table of the claims, as its unreadable rows name it.
pub(crate) const TABLE: &str = "record_claims";

/// The most spent claims one step clears: a person may hold hundreds of thousands, and no step may
/// take the time to delete them all. It is over 1, so clearing outruns recording.
const CLEARED_AT_ONCE: i64 = 1_000;

/// Why a step could not claim its ids: each module's store answers it with its own error.
#[derive(Debug)]
pub enum ClaimsError {
    /// An id is not the try's to use.
    Refused(ClaimError),
    /// The database could not answer.
    Database(DatabaseUnavailable),
    /// The count of a person's claims is none a count can be.
    Unreadable,
}

impl fmt::Display for ClaimsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => refusal.fmt(f),
            Self::Database(cause) => write!(f, "cannot use the claims: {cause}"),
            Self::Unreadable => write!(f, "a row of barras.{TABLE} cannot be read"),
        }
    }
}

impl std::error::Error for ClaimsError {}

impl From<ClaimError> for ClaimsError {
    fn from(refusal: ClaimError) -> Self {
        Self::Refused(refusal)
    }
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> ClaimsError {
    ClaimsError::Database(DatabaseUnavailable::from(&error))
}

/// A step whose ids are claimed.
pub(crate) enum Claimed {
    /// The first try: the step goes on to make the record, or is dropped, and the claim with it.
    First(sqlx::Transaction<'static, Postgres>),
    /// An earlier try made the record, which stays until the step ends: the step only reads it.
    Repeat(sqlx::Transaction<'static, Postgres>),
}

/// Starts the step of a try at making a record under each id, with what it sent, holding the person,
/// and claims the ids in their own order, so that two steps with ids in common wait for each other
/// in one order. One claimed already is `claim::decide`'s, and several together `claim::all_repeat`'s.
pub(crate) async fn claiming(
    pool: &PgPool,
    user: UserId,
    tries: &[(Uuid, &Content)],
) -> Result<Claimed, ClaimsError> {
    let (mut step, is_there) = step_holding(pool, user).await.map_err(database)?;
    // Whom the purge took has no row a claim could name. The write goes on without one, and finds
    // nothing of theirs.
    if !is_there {
        return Ok(Claimed::First(step));
    }
    let mut tries = tries.to_vec();
    tries.sort_by_key(|(id, _)| *id);
    let mut repeats = Vec::with_capacity(tries.len());
    for (id, sent) in tries {
        repeats.push(is_repeat(&mut step, user, id, sent).await?);
    }
    if claim::all_repeat(&repeats)? {
        Ok(Claimed::Repeat(step))
    } else {
        Ok(Claimed::First(step))
    }
}

/// Claims `id`, or says that an earlier try of the same content did.
async fn is_repeat(
    step: &mut PgConnection,
    user: UserId,
    id: Uuid,
    sent: &Content,
) -> Result<bool, ClaimsError> {
    // It waits for another try at the same id to end. That one refused, its claim is gone and this
    // one is the first.
    let claimed = sqlx::query!(
        "INSERT INTO barras.record_claims (id, user_id, kind, digest) \
         VALUES ($1, $2, $3, sha256(convert_to($4, 'UTF8'))) \
         ON CONFLICT (id) DO NOTHING",
        id,
        user.as_uuid(),
        sent.kind().code(),
        sent.as_str(),
    )
    .execute(&mut *step)
    .await
    .map_err(database)?;
    if claimed.rows_affected() == 1 {
        return Ok(false);
    }
    // A statement of its own, since the one that waited reads as of before its wait. The lock keeps
    // the record from being deleted between this and the reading of it.
    let found = sqlx::query!(
        r#"SELECT digest, sha256(convert_to($3, 'UTF8')) AS "sent!"
           FROM barras.record_claims
           WHERE id = $1 AND user_id = $2
           FOR SHARE"#,
        id,
        user.as_uuid(),
        sent.as_str(),
    )
    .fetch_optional(&mut *step)
    .await
    .map_err(database)?;
    let (found, sent) = match found {
        Some(row) => (
            Some(row.digest.map_or(Claim::Deleted, Claim::Kept)),
            row.sent,
        ),
        None => (None, Vec::new()),
    };
    claim::decide(found.as_ref(), &sent)?;
    Ok(true)
}

/// Starts the step that deletes the person's records of `kind` under `ids`, holding the person, and
/// leaves each id claimed by a deleted record, with nothing of what was sent, in the order
/// `claiming` takes. A record made with no claim gets one, so that its id stays spent. A claim of
/// another person's, or of a record of another kind, is not this record's and stays as it is. A step
/// that then finds no record is dropped, and all of this with it.
pub(crate) async fn deleting(
    pool: &PgPool,
    user: UserId,
    kind: RecordKind,
    ids: &[Uuid],
    at: OffsetDateTime,
) -> Result<sqlx::Transaction<'static, Postgres>, ClaimsError> {
    let (mut step, is_there) = step_holding(pool, user).await.map_err(database)?;
    if is_there {
        let mut ids = ids.to_vec();
        ids.sort();
        for id in ids {
            sqlx::query!(
                "INSERT INTO barras.record_claims AS c (id, user_id, kind, deleted_at) \
                 VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (id) DO UPDATE SET digest = NULL, deleted_at = EXCLUDED.deleted_at \
                 WHERE c.user_id = EXCLUDED.user_id AND c.kind = EXCLUDED.kind",
                id,
                user.as_uuid(),
                kind.code(),
                at,
            )
            .execute(&mut *step)
            .await
            .map_err(database)?;
        }
        clear_spent(&mut step, user, at).await?;
    }
    Ok(step)
}

/// How many of the person's records deleted by `at` still guard their ids, which a first try is
/// judged by, once it has cleared some of those that guard none. The spent ones left never count, so
/// a person is free as soon as theirs expire, however many are still to be cleared.
pub(crate) async fn deleted(
    step: &mut PgConnection,
    user: UserId,
    at: OffsetDateTime,
) -> Result<usize, ClaimsError> {
    clear_spent(step, user, at).await?;
    deleted_uncleared(step, user, at).await
}

/// As `deleted`, but clearing none: the job that records what repeats may read the claims and never
/// delete one (BAR-115 plan R10).
pub(crate) async fn deleted_uncleared(
    step: &mut PgConnection,
    user: UserId,
    at: OffsetDateTime,
) -> Result<usize, ClaimsError> {
    let deleted = sqlx::query_scalar!(
        r#"SELECT count(*) AS "deleted!" FROM barras.record_claims
           WHERE user_id = $1 AND deleted_at >= $2"#,
        user.as_uuid(),
        claim::spent_before(at),
    )
    .fetch_one(step)
    .await
    .map_err(database)?;
    usize::try_from(deleted).map_err(|_| ClaimsError::Unreadable)
}

/// Deletes the oldest of the person's claims of deleted records whose ids no try may claim any more,
/// at most `CLEARED_AT_ONCE`. It passes over one that another step holds, and waits for none: the
/// next step clears it.
async fn clear_spent(
    connection: &mut PgConnection,
    user: UserId,
    at: OffsetDateTime,
) -> Result<(), ClaimsError> {
    // An array, which is read once: a plan may run a subquery of `IN` again for each row, and its
    // limit would start over.
    sqlx::query!(
        "DELETE FROM barras.record_claims \
         WHERE id = ANY(ARRAY( \
             SELECT id FROM barras.record_claims \
             WHERE user_id = $1 AND deleted_at < $2 \
             ORDER BY deleted_at \
             LIMIT $3 \
             FOR UPDATE SKIP LOCKED \
         ))",
        user.as_uuid(),
        claim::spent_before(at),
        CLEARED_AT_ONCE,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(())
}
