//! `DeviceTokenStore` on `barras.device_tokens`, with `barras.sessions` for which sessions are live
//! and, for a notification's targets, `barras.notification_preferences` and `barras.user_settings`
//! (BAR-97 spec §3.15; BAR-31 plan R4, R5, S2, S4). The writes take the primary pool; `targets`,
//! which a sender reads once per notification and no write of the person's precedes, takes the
//! read pool. A session is live by identity's rule, the bounds of `SessionLifetimes::live_after`,
//! so the lifetimes live in identity alone. A token is bound to a statement and read back by
//! `targets` alone; no error holds one.

use async_trait::async_trait;
use barras_identity::domain::session::SessionLifetimes;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{SessionId, UserId};
use barras_settings::domain::errors::SettingsError;
use barras_settings::domain::language::Language;
use barras_settings::domain::notification_kind::NotificationKind;
use barras_settings::domain::push_ticket::PushTicket;
use barras_settings::domain::push_token::PushToken;
use barras_settings::ports::{DeviceTokenStore, MOST_PHONES, SessionToken, Targets};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;

/// The tables whose rows `targets` reads back, as their unreadable rows name them.
const TABLE: &str = "device_tokens";
const SETTINGS: &str = "user_settings";

/// The SQLSTATE of a unique index refusing a row.
const UNIQUE_VIOLATION: &str = "23505";

/// The push token of each session.
#[derive(Debug, Clone)]
pub struct DeviceTokenRepository {
    primary: PgPool,
    read: PgPool,
    lifetimes: SessionLifetimes,
}

impl DeviceTokenRepository {
    pub fn new(pools: &Pools, lifetimes: SessionLifetimes) -> Self {
        Self {
            primary: pools.primary().clone(),
            read: pools.read().clone(),
            lifetimes,
        }
    }

    /// One try of `keep`, in a transaction of its own.
    async fn keep_once(
        &self,
        user: UserId,
        session: SessionId,
        token: &PushToken,
        now: OffsetDateTime,
    ) -> Result<(), sqlx::Error> {
        let mut transaction = self.primary.begin().await?;
        // The token's row of any other session goes first, so that the write below moves the token
        // rather than failing the unique index on it (R5).
        sqlx::query!(
            "DELETE FROM barras.device_tokens WHERE token = $1 AND session_id <> $2",
            token.as_str(),
            session.as_uuid(),
        )
        .execute(&mut *transaction)
        .await?;
        // From the session's own row, so that a session gone, or another person's, writes nothing
        // (R4). A purge that deletes the session after this read fails the foreign key, 23503,
        // which answers unavailable as any other failure does.
        let written = sqlx::query!(
            "INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at)
             SELECT s.id, s.user_id, $3, $4
             FROM barras.sessions s
             WHERE s.id = $1 AND s.user_id = $2
             ON CONFLICT (session_id)
             DO UPDATE SET token = excluded.token, updated_at = excluded.updated_at",
            session.as_uuid(),
            user.as_uuid(),
            token.as_str(),
            now,
        )
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        if written == 0 {
            // A session that wrote nothing takes the token from no other either.
            return transaction.rollback().await;
        }
        transaction.commit().await
    }
}

/// Runs `attempt`, then once more when it failed a unique index: a write of the same token by
/// another session that committed while this one waited for it. Its second try sees that row and
/// moves it, so the later write wins; a second failure is answered as it came (R5).
async fn once_more_on_unique<F, Fut>(mut attempt: F) -> Result<(), sqlx::Error>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(), sqlx::Error>>,
{
    match attempt().await {
        Err(error) if unique_violation(&error) => attempt().await,
        answer => answer,
    }
}

/// Whether a statement failed a unique index.
fn unique_violation(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|refusal| refusal.code())
        .is_some_and(|code| code == UNIQUE_VIOLATION)
}

#[async_trait]
impl DeviceTokenStore for DeviceTokenRepository {
    async fn keep(
        &self,
        user: UserId,
        session: SessionId,
        token: &PushToken,
        now: OffsetDateTime,
    ) -> Result<(), SettingsError> {
        // Two sessions that write one token at once: the second waits for the first, then fails
        // the unique index, and tries once more.
        once_more_on_unique(move || self.keep_once(user, session, token, now))
            .await
            .map_err(database)
    }

    async fn forget(&self, user: UserId, session: SessionId) -> Result<(), SettingsError> {
        sqlx::query!(
            "DELETE FROM barras.device_tokens WHERE session_id = $1 AND user_id = $2",
            session.as_uuid(),
            user.as_uuid(),
        )
        .execute(&self.primary)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn targets(
        &self,
        user: UserId,
        kind: NotificationKind,
        now: OffsetDateTime,
    ) -> Result<Targets, SettingsError> {
        let live = self.lifetimes.live_after(now);
        // One row for any person: each scalar subquery answers null when it finds none, and an
        // aggregate without groups one row, its two arrays in the same order. A session
        // is live when it is not revoked and started and was last used strictly after the bounds,
        // the condition `prune` negates.
        let row = sqlx::query_as!(
            TargetsRow,
            "SELECT (SELECT n.enabled FROM barras.notification_preferences n
                     WHERE n.user_id = $1 AND n.kind = $2) AS \"choice?\",
                    (SELECT u.language FROM barras.user_settings u
                     WHERE u.user_id = $1) AS \"language?\",
                    coalesce(array_agg(d.session_id ORDER BY d.session_id), '{}') AS \"sessions!\",
                    coalesce(array_agg(d.token ORDER BY d.session_id), '{}') AS \"tokens!\"
             FROM (
                 SELECT held.session_id, held.token
                 FROM barras.device_tokens held
                 JOIN barras.sessions s ON s.id = held.session_id
                 WHERE held.user_id = $1
                   AND s.revoked_at IS NULL
                   AND s.created_at > $3
                   AND s.last_used_at > $4
                 ORDER BY s.last_used_at DESC, held.session_id
                 LIMIT $5
             ) AS d",
            user.as_uuid(),
            kind.code(),
            live.created_at,
            live.last_used_at,
            i64::from(MOST_PHONES),
        )
        .fetch_one(&self.read)
        .await
        .map_err(database)?;
        Targets::try_from(row)
    }

    async fn forget_tokens(&self, tokens: &[PushToken]) -> Result<u64, SettingsError> {
        let tokens: Vec<&str> = tokens.iter().map(PushToken::as_str).collect();
        let deleted = sqlx::query!(
            "DELETE FROM barras.device_tokens WHERE token = ANY($1::text[])",
            &tokens as &[&str],
        )
        .execute(&self.primary)
        .await
        .map_err(database)?
        .rows_affected();
        Ok(deleted)
    }

    async fn forget_unchanged(&self, tickets: &[PushTicket]) -> Result<u64, SettingsError> {
        let (sessions, times): (Vec<Uuid>, Vec<OffsetDateTime>) = tickets
            .iter()
            .map(|ticket| (ticket.session.as_uuid(), ticket.sent_at))
            .unzip();
        let deleted = sqlx::query!(
            "WITH stale AS (
                 SELECT d.session_id
                 FROM barras.device_tokens d
                 JOIN UNNEST($1::uuid[], $2::timestamptz[]) AS sent (session_id, sent_at)
                     ON sent.session_id = d.session_id
                 WHERE d.updated_at <= sent.sent_at
                 FOR UPDATE OF d SKIP LOCKED
             )
             DELETE FROM barras.device_tokens d USING stale WHERE d.session_id = stale.session_id",
            &sessions,
            &times,
        )
        .execute(&self.primary)
        .await
        .map_err(database)?
        .rows_affected();
        Ok(deleted)
    }

    async fn prune(&self, now: OffsetDateTime) -> Result<u64, SettingsError> {
        let live = self.lifetimes.live_after(now);
        // The exact negation of `targets`' condition, which no null can blur: `revoked_at IS NULL`
        // is never null, and the two times are NOT NULL.
        let deleted = sqlx::query!(
            "DELETE FROM barras.device_tokens d
             USING barras.sessions s
             WHERE s.id = d.session_id
               AND NOT (s.revoked_at IS NULL
                        AND s.created_at > $1
                        AND s.last_used_at > $2)",
            live.created_at,
            live.last_used_at,
        )
        .execute(&self.primary)
        .await
        .map_err(database)?
        .rows_affected();
        Ok(deleted)
    }
}

/// What `targets` reads: the person's switch for the kind, their language and their live tokens.
/// No `Debug`, since it holds tokens.
struct TargetsRow {
    choice: Option<bool>,
    language: Option<String>,
    sessions: Vec<Uuid>,
    /// The token of each of the sessions, in their order.
    tokens: Vec<String>,
}

impl From<Targets> for TargetsRow {
    fn from(targets: Targets) -> Self {
        Self {
            choice: targets.choice,
            language: targets.language.map(|language| language.code().to_owned()),
            sessions: targets
                .tokens
                .iter()
                .map(|target| target.session.as_uuid())
                .collect(),
            tokens: targets
                .tokens
                .iter()
                .map(|target| target.token.as_str().to_owned())
                .collect(),
        }
    }
}

impl TryFrom<TargetsRow> for Targets {
    type Error = SettingsError;

    fn try_from(row: TargetsRow) -> Result<Self, Self::Error> {
        Ok(Self {
            choice: row.choice,
            language: row
                .language
                .as_deref()
                .map(fixed_code::read::<Language>)
                .transpose()
                .map_err(|_| StoreError::Unreadable { table: SETTINGS })?,
            tokens: row
                .sessions
                .into_iter()
                .zip(&row.tokens)
                .map(|(session, token)| {
                    PushToken::new(token).map(|token| SessionToken {
                        session: SessionId::from_uuid(session),
                        token,
                    })
                })
                .collect::<Result<_, _>>()
                .map_err(|_| StoreError::Unreadable { table: TABLE })?,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::unavailable::tests::ServerError;

    fn token(n: u8) -> PushToken {
        PushToken::new(&format!("ExponentPushToken[token-{n}]")).unwrap()
    }

    fn session(n: u8) -> SessionId {
        SessionId::from_uuid(Uuid::from_u128(u128::from(n)))
    }

    fn every_target() -> Targets {
        Targets {
            choice: Some(false),
            language: Some(Language::En),
            tokens: [1, 2]
                .map(|n| SessionToken {
                    session: session(n),
                    token: token(n),
                })
                .to_vec(),
        }
    }

    fn unreadable(table: &str, breaks: fn(&mut TargetsRow)) {
        let mut row = TargetsRow::from(every_target());
        breaks(&mut row);
        let error = Targets::try_from(row).unwrap_err();
        assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause,
            Some(format!("a row of barras.{table} cannot be read"))
        );
    }

    #[test]
    fn targets_round_trip_through_their_row() {
        let row = TargetsRow::from(every_target());
        assert_eq!(row.choice, Some(false));
        assert_eq!(row.language.as_deref(), Some("en"));
        assert_eq!(
            row.tokens,
            ["ExponentPushToken[token-1]", "ExponentPushToken[token-2]"]
        );
        assert_eq!(row.sessions, [1, 2].map(|n| session(n).as_uuid()));
        assert_eq!(Targets::try_from(row).unwrap(), every_target());
    }

    #[test]
    fn a_person_with_nothing_round_trips_through_a_row_of_nulls() {
        let row = TargetsRow::from(Targets::default());
        assert_eq!((row.choice, row.language.as_deref()), (None, None));
        assert!(row.sessions.is_empty() && row.tokens.is_empty());
        assert_eq!(Targets::try_from(row).unwrap(), Targets::default());
    }

    #[test]
    fn a_token_that_is_not_one_is_unreadable_and_never_quoted() {
        unreadable(TABLE, |row| row.tokens[1] = "not-a-token".to_owned());
    }

    #[test]
    fn a_language_outside_its_catalog_is_unreadable() {
        unreadable(SETTINGS, |row| row.language = Some("fr".to_owned()));
    }

    /// The SQLSTATE each try answers, `None` for a success, and how many tries `once_more_on_unique`
    /// made of them.
    async fn tried(answers: &[Option<&'static str>]) -> (Result<(), sqlx::Error>, usize) {
        let mut tries = 0;
        let answer = once_more_on_unique(|| {
            let answer = match answers[tries] {
                None => Ok(()),
                Some(code) => Err(ServerError::error(Some(code))),
            };
            tries += 1;
            std::future::ready(answer)
        })
        .await;
        (answer, tries)
    }

    fn sqlstate(answer: Result<(), sqlx::Error>) -> String {
        let error = answer.unwrap_err();
        let refusal = error.as_database_error().unwrap();
        refusal.code().unwrap().into_owned()
    }

    #[tokio::test]
    async fn a_write_that_fails_a_unique_index_is_tried_once_more() {
        let (answer, tries) = tried(&[Some("23505"), None]).await;
        assert!(answer.is_ok());
        assert_eq!(tries, 2);
    }

    #[tokio::test]
    async fn a_second_failure_of_the_unique_index_is_an_outage() {
        let (answer, tries) = tried(&[Some("23505"), Some("23505"), None]).await;
        assert_eq!(tries, 2);
        let error = database(answer.unwrap_err());
        assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
    }

    #[tokio::test]
    async fn any_other_failure_or_a_success_is_tried_once() {
        let (answer, tries) = tried(&[Some("23503"), None]).await;
        assert_eq!((sqlstate(answer), tries), ("23503".to_owned(), 1));
        let (answer, tries) = tried(&[None, Some("23505")]).await;
        assert!(answer.is_ok());
        assert_eq!(tries, 1);
        assert!(!unique_violation(&sqlx::Error::PoolTimedOut));
    }
}
