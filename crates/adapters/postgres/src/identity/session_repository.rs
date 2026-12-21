//! `SessionStore` on `barras.sessions` and `barras.refresh_tokens`, on the primary pool: each
//! refresh is one transaction under its session's lock, decided by `rotation::decide`, and each
//! closing one under its person's lock, by a session `live_asker` finds live.

use async_trait::async_trait;
use barras_identity::domain::account::Account;
use barras_identity::domain::device_name::DeviceName;
use barras_identity::domain::digests::TokenHash;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::rotation::{self, PresentedToken, RefreshState, Rotation};
use barras_identity::domain::session::{
    Asker, LISTED_SESSIONS, LiveSession, NewSession, Revocation, Session, SessionLifetimes,
};
use barras_identity::ports::{Refreshed, Rotated, SessionStore};
use barras_kernel::{SessionId, UserId};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::account_repository::read_account;
use super::{StoreError, database};
use crate::Pools;

/// The sessions, each with the refresh tokens it was given.
#[derive(Debug, Clone)]
pub struct SessionRepository {
    pool: PgPool,
}

impl SessionRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl SessionStore for SessionRepository {
    async fn rotate(
        &self,
        presented: TokenHash,
        replacement: TokenHash,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Refreshed, IdentityError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let Some(state) = locked_state(&mut transaction, presented).await? else {
            return Ok(Refreshed::Refused);
        };
        let rotation = rotation::decide(&state, lifetimes, now);
        let session = state.session.id;
        write(
            &mut transaction,
            rotation,
            presented,
            replacement,
            session.as_uuid(),
            now,
        )
        .await?;
        let refreshed = match rotation {
            Rotation::Rotate | Rotation::RotateAgain => Refreshed::Rotated(Rotated {
                session,
                created_at: state.session.created_at,
                account: used(&mut transaction, &state.session, now).await?,
            }),
            Rotation::Revoke(_) => Refreshed::Reused(session),
            // A refusal wrote nothing, so its commit only releases the lock.
            Rotation::Refuse(_) => Refreshed::Refused,
        };
        transaction.commit().await.map_err(database)?;
        Ok(refreshed)
    }

    async fn end(&self, token: TokenHash, now: OffsetDateTime) -> Result<(), IdentityError> {
        // A session revoked already keeps the time and the reason of its first revocation.
        sqlx::query!(
            "UPDATE barras.sessions SET revoked_at = $2, revoked_reason = $3 \
             WHERE id = (SELECT session_id FROM barras.refresh_tokens WHERE sha256 = $1) \
             AND revoked_at IS NULL",
            token.as_bytes().as_slice(),
            now,
            reason(Revocation::SignedOut),
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn live(
        &self,
        user: UserId,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Vec<LiveSession>, IdentityError> {
        let live_after = lifetimes.live_after(now);
        let rows = sqlx::query_as!(
            LiveSessionRow,
            "SELECT id, device_name, created_at, last_used_at FROM barras.sessions \
             WHERE user_id = $1 AND revoked_at IS NULL AND created_at > $2 AND last_used_at > $3 \
             ORDER BY last_used_at DESC, id LIMIT $4",
            user.as_uuid(),
            live_after.created_at,
            live_after.last_used_at,
            LISTED_SESSIONS as i64,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(LiveSession::try_from).collect()
    }

    async fn close(
        &self,
        asker: Asker,
        session: SessionId,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<(), IdentityError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        live_asker(&mut transaction, asker, now, lifetimes).await?;
        let target = locked_session(&mut transaction, asker.user, session).await?;
        if !target.is_some_and(|target| target.is_live_of(asker.user, lifetimes, now)) {
            return Err(IdentityError::SessionNotFound);
        }
        revoke(&mut transaction, session.as_uuid(), Revocation::Closed, now).await?;
        transaction.commit().await.map_err(database)
    }

    async fn close_others(
        &self,
        asker: Asker,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<u64, IdentityError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        live_asker(&mut transaction, asker, now, lifetimes).await?;
        let live_after = lifetimes.live_after(now);
        let closed = sqlx::query!(
            "UPDATE barras.sessions SET revoked_at = $3, revoked_reason = $4 \
             WHERE user_id = $1 AND id <> $2 \
             AND revoked_at IS NULL AND created_at > $5 AND last_used_at > $6",
            asker.user.as_uuid(),
            asker.session.as_uuid(),
            now,
            reason(Revocation::Closed),
            live_after.created_at,
            live_after.last_used_at,
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        Ok(closed.rows_affected())
    }
}

/// Ends every session of `user` live by `lifetimes` at `now`, for `revocation`. A session ended
/// already keeps its first reason.
pub(super) async fn revoke_live_sessions(
    connection: &mut PgConnection,
    user: UserId,
    revocation: Revocation,
    now: OffsetDateTime,
    lifetimes: SessionLifetimes,
) -> Result<(), IdentityError> {
    let live_after = lifetimes.live_after(now);
    sqlx::query!(
        "UPDATE barras.sessions SET revoked_at = $2, revoked_reason = $3 \
         WHERE user_id = $1 AND revoked_at IS NULL AND created_at > $4 AND last_used_at > $5",
        user.as_uuid(),
        now,
        reason(revocation),
        live_after.created_at,
        live_after.last_used_at,
    )
    .execute(connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// Locks the person of `asker` and then the asking session, for the rest of the transaction, and
/// refuses with `SessionEnded` unless it is a live session of theirs at `now`. The writes that
/// only a live session may make start with it. It answers the person's address as the locked row
/// holds it, not parsed, so that a write which needs no address never fails on one.
pub(super) async fn live_asker(
    connection: &mut PgConnection,
    asker: Asker,
    now: OffsetDateTime,
    lifetimes: SessionLifetimes,
) -> Result<String, IdentityError> {
    // The person's row comes first, so that their checked writes run one after the other: of two
    // sessions that close each other at once, the second finds itself closed, and neither waits
    // for the other's row. NO KEY, so that a new row that refers to the person never waits.
    let email = sqlx::query_scalar!(
        "SELECT email FROM barras.users WHERE id = $1 FOR NO KEY UPDATE",
        asker.user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?
    .ok_or(IdentityError::SessionEnded)?;
    // A statement of its own, once the person's lock is held: under READ COMMITTED it sees what
    // the write that held the lock committed.
    let session = locked_session(connection, asker.user, asker.session).await?;
    if session.is_some_and(|session| session.is_live_of(asker.user, lifetimes, now)) {
        Ok(email)
    } else {
        Err(IdentityError::SessionEnded)
    }
}

/// The session of `user` with `id`, read under its lock. Nobody else's session is ever locked: two
/// people who name each other's would each hold the one that the other waits for.
async fn locked_session(
    connection: &mut PgConnection,
    user: UserId,
    id: SessionId,
) -> Result<Option<Session>, IdentityError> {
    let session = sqlx::query_as!(
        SessionRow,
        r#"SELECT id, user_id, created_at, last_used_at, revoked_at IS NOT NULL AS "revoked!"
           FROM barras.sessions WHERE id = $1 AND user_id = $2 FOR UPDATE"#,
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    Ok(session.map(Session::from))
}

/// The state of the session that `presented` belongs to, read under the session's lock; `None`
/// when no session has that token.
async fn locked_state(
    connection: &mut PgConnection,
    presented: TokenHash,
) -> Result<Option<RefreshState>, IdentityError> {
    let session = sqlx::query_as!(
        SessionRow,
        r#"SELECT id, user_id, created_at, last_used_at, revoked_at IS NOT NULL AS "revoked!"
           FROM barras.sessions
           WHERE id = (SELECT session_id FROM barras.refresh_tokens WHERE sha256 = $1)
           FOR UPDATE"#,
        presented.as_bytes().as_slice(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    let Some(session) = session.map(Session::from) else {
        return Ok(None);
    };
    // The tokens are read by a statement of their own, once the lock is held: under READ
    // COMMITTED it sees what a rotation of the same session committed while this one waited,
    // which a read joined to the lock's statement would not.
    let token = sqlx::query_as!(
        TokenRow,
        r#"SELECT presented.replaced_at,
                  presented.replaced_by IS NOT NULL AS "replaced!",
                  successor.replaced_at IS NULL AS "successor_unused!"
           FROM barras.refresh_tokens presented
           LEFT JOIN barras.refresh_tokens successor
             ON successor.sha256 = presented.replaced_by
           WHERE presented.sha256 = $1"#,
        presented.as_bytes().as_slice(),
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    Ok(Some(RefreshState {
        session,
        token: PresentedToken::try_from(token)?,
    }))
}

/// Writes what `rotation` decided for `session`, where `presented` was presented and
/// `replacement` is the token that takes its place. A refusal writes nothing.
async fn write(
    connection: &mut PgConnection,
    rotation: Rotation,
    presented: TokenHash,
    replacement: TokenHash,
    session: Uuid,
    now: OffsetDateTime,
) -> Result<(), IdentityError> {
    match rotation {
        Rotation::Rotate => replace(connection, presented, replacement, session, now).await?,
        Rotation::RotateAgain => {
            replace_again(connection, presented, replacement, session, now).await?;
        }
        Rotation::Revoke(revocation) => revoke(connection, session, revocation, now).await?,
        Rotation::Refuse(_) => {}
    }
    Ok(())
}

/// Replaces the live `presented` with `replacement`.
async fn replace(
    connection: &mut PgConnection,
    presented: TokenHash,
    replacement: TokenHash,
    session: Uuid,
    now: OffsetDateTime,
) -> Result<(), IdentityError> {
    // The successor's row comes first: the presented row's `replaced_by` refers to it.
    insert_token(connection, replacement, session, now).await?;
    sqlx::query!(
        "UPDATE barras.refresh_tokens SET replaced_at = $2, replaced_by = $3 \
         WHERE sha256 = $1",
        presented.as_bytes().as_slice(),
        now,
        replacement.as_bytes().as_slice(),
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// Replaces `presented` once more, its answer lost, and retires the successor it was given.
async fn replace_again(
    connection: &mut PgConnection,
    presented: TokenHash,
    replacement: TokenHash,
    session: Uuid,
    now: OffsetDateTime,
) -> Result<(), IdentityError> {
    // Retired: replaced, by no token. The presented row keeps its successor, so the
    // next time it is presented, its grace is spent.
    sqlx::query!(
        "UPDATE barras.refresh_tokens SET replaced_at = $2 WHERE sha256 = \
         (SELECT replaced_by FROM barras.refresh_tokens WHERE sha256 = $1)",
        presented.as_bytes().as_slice(),
        now,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    insert_token(connection, replacement, session, now).await?;
    Ok(())
}

/// Moves the last use of `session` to `now`, and reads its user's account.
async fn used(
    connection: &mut PgConnection,
    session: &Session,
    now: OffsetDateTime,
) -> Result<Account, IdentityError> {
    sqlx::query!(
        "UPDATE barras.sessions SET last_used_at = $2 WHERE id = $1",
        session.id.as_uuid(),
        now,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    read_account(connection, session.user.as_uuid()).await
}

/// Starts `session` for `user` at `now`.
pub(super) async fn start_session(
    connection: &mut PgConnection,
    user: Uuid,
    session: NewSession,
    now: OffsetDateTime,
) -> Result<SessionId, IdentityError> {
    let id = SessionId::generate();
    sqlx::query!(
        "INSERT INTO barras.sessions (id, user_id, device_name, created_at, last_used_at) \
         VALUES ($1, $2, $3, $4, $4)",
        id.as_uuid(),
        user,
        session.device_name.as_ref().map(DeviceName::as_str),
        now,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    insert_token(connection, session.token, id.as_uuid(), now).await?;
    Ok(id)
}

async fn insert_token(
    connection: &mut PgConnection,
    token: TokenHash,
    session: Uuid,
    now: OffsetDateTime,
) -> Result<(), IdentityError> {
    sqlx::query!(
        "INSERT INTO barras.refresh_tokens (sha256, session_id, created_at) VALUES ($1, $2, $3)",
        token.as_bytes().as_slice(),
        session,
        now,
    )
    .execute(connection)
    .await
    .map_err(database)?;
    Ok(())
}

async fn revoke(
    connection: &mut PgConnection,
    session: Uuid,
    revocation: Revocation,
    now: OffsetDateTime,
) -> Result<(), IdentityError> {
    sqlx::query!(
        "UPDATE barras.sessions SET revoked_at = $2, revoked_reason = $3 WHERE id = $1",
        session,
        now,
        reason(revocation),
    )
    .execute(connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// `revoked_reason` of a revocation, as the column's CHECK names it.
fn reason(revocation: Revocation) -> &'static str {
    match revocation {
        Revocation::SignedOut => "sign_out",
        Revocation::Reuse => "reuse",
        Revocation::Closed => "closed",
        Revocation::AccountDeletion => "account_deletion",
    }
}

/// A row of `barras.sessions`, as a refresh and a closing read it under its lock.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionRow {
    id: Uuid,
    user_id: Uuid,
    created_at: OffsetDateTime,
    last_used_at: OffsetDateTime,
    revoked: bool,
}

impl From<Session> for SessionRow {
    fn from(session: Session) -> Self {
        Self {
            id: session.id.as_uuid(),
            user_id: session.user.as_uuid(),
            created_at: session.created_at,
            last_used_at: session.last_used_at,
            revoked: session.revoked,
        }
    }
}

impl From<SessionRow> for Session {
    fn from(row: SessionRow) -> Self {
        Self {
            id: SessionId::from_uuid(row.id),
            user: UserId::from_uuid(row.user_id),
            created_at: row.created_at,
            last_used_at: row.last_used_at,
            revoked: row.revoked,
        }
    }
}

/// A row of `barras.sessions`, as the list of a person's live sessions reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LiveSessionRow {
    id: Uuid,
    device_name: Option<String>,
    created_at: OffsetDateTime,
    last_used_at: OffsetDateTime,
}

impl From<LiveSession> for LiveSessionRow {
    fn from(session: LiveSession) -> Self {
        Self {
            id: session.id.as_uuid(),
            device_name: session.device_name.map(|name| name.as_str().to_owned()),
            created_at: session.created_at,
            last_used_at: session.last_used_at,
        }
    }
}

impl TryFrom<LiveSessionRow> for LiveSession {
    type Error = IdentityError;

    fn try_from(row: LiveSessionRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: SessionId::from_uuid(row.id),
            device_name: row
                .device_name
                .map(|name| DeviceName::parse(&name))
                .transpose()
                .map_err(|_| StoreError::Unreadable { table: "sessions" })?,
            created_at: row.created_at,
            last_used_at: row.last_used_at,
        })
    }
}

/// The presented token's row: when it was replaced, whether by a token, and whether that
/// successor is unused. The foreign key keeps the successor's row whenever `replaced` holds, so
/// `successor_unused` is read only then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TokenRow {
    replaced_at: Option<OffsetDateTime>,
    replaced: bool,
    successor_unused: bool,
}

impl From<PresentedToken> for TokenRow {
    fn from(token: PresentedToken) -> Self {
        match token {
            PresentedToken::Live => Self {
                replaced_at: None,
                replaced: false,
                successor_unused: true,
            },
            PresentedToken::Replaced {
                at,
                successor_unused,
            } => Self {
                replaced_at: Some(at),
                replaced: true,
                successor_unused,
            },
            // A retired row has no successor, so the left join reads its columns as null.
            PresentedToken::Retired => Self {
                replaced_at: Some(OffsetDateTime::UNIX_EPOCH),
                replaced: false,
                successor_unused: true,
            },
        }
    }
}

impl TryFrom<TokenRow> for PresentedToken {
    type Error = IdentityError;

    fn try_from(row: TokenRow) -> Result<Self, Self::Error> {
        match (row.replaced_at, row.replaced) {
            (None, false) => Ok(Self::Live),
            (Some(at), true) => Ok(Self::Replaced {
                at,
                successor_unused: row.successor_unused,
            }),
            (Some(_), false) => Ok(Self::Retired),
            // The table's CHECK refuses a successor without the time of the replacement.
            (None, true) => Err(StoreError::Unreadable {
                table: "refresh_tokens",
            }
            .into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + seconds).unwrap()
    }

    #[test]
    fn a_session_round_trips_through_its_row() {
        for revoked in [false, true] {
            let session = Session {
                id: SessionId::from_uuid(Uuid::from_u128(1)),
                user: UserId::from_uuid(Uuid::from_u128(2)),
                created_at: at(0),
                last_used_at: at(60),
                revoked,
            };
            let row = SessionRow::from(session.clone());
            assert_eq!(row.id, Uuid::from_u128(1));
            assert_eq!(row.user_id, Uuid::from_u128(2));
            assert_eq!(Session::from(row), session);
        }
    }

    #[test]
    fn a_live_session_round_trips_through_its_row() {
        for device_name in [None, Some("iPhone 17 Pro")] {
            let session = LiveSession {
                id: SessionId::from_uuid(Uuid::from_u128(1)),
                device_name: device_name.map(|name| DeviceName::parse(name).unwrap()),
                created_at: at(0),
                last_used_at: at(60),
            };
            let row = LiveSessionRow::from(session.clone());
            assert_eq!(row.id, Uuid::from_u128(1));
            assert_eq!(row.device_name.as_deref(), device_name);
            assert_eq!((row.created_at, row.last_used_at), (at(0), at(60)));
            assert_eq!(LiveSession::try_from(row).unwrap(), session);
        }
    }

    #[test]
    fn a_device_name_the_type_refuses_is_unreadable() {
        let row = LiveSessionRow {
            id: Uuid::from_u128(1),
            device_name: Some(String::new()),
            created_at: at(0),
            last_used_at: at(60),
        };
        let error = LiveSession::try_from(row).unwrap_err();
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.sessions cannot be read")
        );
    }

    #[test]
    fn every_state_of_a_token_round_trips_through_its_row() {
        let states = [
            PresentedToken::Live,
            PresentedToken::Replaced {
                at: at(5),
                successor_unused: true,
            },
            PresentedToken::Replaced {
                at: at(5),
                successor_unused: false,
            },
            PresentedToken::Retired,
        ];
        for state in states {
            assert_eq!(
                PresentedToken::try_from(TokenRow::from(state)).unwrap(),
                state
            );
        }
    }

    #[test]
    fn a_token_without_a_successor_writes_its_successor_unused_as_the_left_join_reads_it() {
        // No successor's row joins, so `successor.replaced_at IS NULL` reads true.
        for (state, replaced_at) in [
            (PresentedToken::Live, None),
            (PresentedToken::Retired, Some(OffsetDateTime::UNIX_EPOCH)),
        ] {
            assert_eq!(
                TokenRow::from(state),
                TokenRow {
                    replaced_at,
                    replaced: false,
                    successor_unused: true,
                }
            );
        }
    }

    #[test]
    fn a_successor_without_the_time_of_the_replacement_is_unreadable() {
        let row = TokenRow {
            replaced_at: None,
            replaced: true,
            successor_unused: true,
        };
        let error = PresentedToken::try_from(row).unwrap_err();
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.refresh_tokens cannot be read")
        );
    }

    #[test]
    fn each_revocation_has_the_reason_the_column_accepts() {
        assert_eq!(reason(Revocation::SignedOut), "sign_out");
        assert_eq!(reason(Revocation::Reuse), "reuse");
        assert_eq!(reason(Revocation::Closed), "closed");
        assert_eq!(reason(Revocation::AccountDeletion), "account_deletion");
    }
}
