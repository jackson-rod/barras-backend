//! The claims of the ids the app gives its records, in `barras.record_claims`: the first write of
//! each step that makes a record or deletes one (ADR-0056; BAR-116 plan R1, R2, R7).
//!
//! Every such step takes its locks in one order: the person, the claim, the lock that orders a
//! person's creates of accounts or of investments, the record's row, the accounts by id, then the
//! category. A deletion takes its claim there too, though it only marks
//! it: taken last, it would wait, its accounts held, for a try at the same id that waits for them.

use barras_capital::domain::claim::{self, Claim, RecordKind};
use barras_capital::domain::content::Content;
use barras_capital::domain::errors::CapitalError;
use barras_kernel::UserId;
use barras_kernel::fixed_code::FixedCode;
use sqlx::{PgConnection, PgPool, Postgres};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{database, step_holding};

/// A step whose id is claimed.
pub(super) enum Claimed {
    /// The first try: the step goes on to make the record, or is dropped, and the claim with it.
    First(sqlx::Transaction<'static, Postgres>),
    /// An earlier try made the record, which stays until the step ends: the step only reads it.
    Repeat(sqlx::Transaction<'static, Postgres>),
}

/// Starts the step of a try at making a record under `id`, holding the person, and claims the id.
/// One claimed already is `claim::decide`'s.
pub(super) async fn claiming(
    pool: &PgPool,
    user: UserId,
    id: Uuid,
    sent: &Content,
) -> Result<Claimed, CapitalError> {
    let (mut step, is_there) = step_holding(pool, user).await?;
    // Whom the purge took has no row a claim could name. The write goes on without one, and finds
    // nothing of theirs.
    if !is_there {
        return Ok(Claimed::First(step));
    }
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
        return Ok(Claimed::First(step));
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
    Ok(Claimed::Repeat(step))
}

/// Starts the step that deletes the person's record of `kind` under `id`, holding the person, and
/// leaves the id claimed by a deleted record, with nothing of what was sent. A record made with no
/// claim gets one, so that its id stays spent. A claim of another person's, or of a record of
/// another kind, is not this record's and stays as it is. A step that then finds no record is
/// dropped, and all of this with it.
pub(super) async fn deleting(
    pool: &PgPool,
    user: UserId,
    kind: RecordKind,
    id: Uuid,
    at: OffsetDateTime,
) -> Result<sqlx::Transaction<'static, Postgres>, CapitalError> {
    let (mut step, is_there) = step_holding(pool, user).await?;
    if is_there {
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
        clear_spent(&mut step, user, at).await?;
    }
    Ok(step)
}

/// Deletes the person's claims of deleted records whose ids no try may claim any more. It passes
/// over one that another step holds, and waits for none: the next deletion clears it.
async fn clear_spent(
    connection: &mut PgConnection,
    user: UserId,
    at: OffsetDateTime,
) -> Result<(), CapitalError> {
    sqlx::query!(
        "DELETE FROM barras.record_claims \
         WHERE id IN ( \
             SELECT id FROM barras.record_claims \
             WHERE user_id = $1 AND deleted_at < $2 \
             FOR UPDATE SKIP LOCKED \
         )",
        user.as_uuid(),
        claim::spent_before(at),
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(())
}
