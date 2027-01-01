//! The push token of each session in Postgres, against a real one in a container of each test's
//! own (BAR-31 plan R4, R5, S2, S4): a token kept, replaced and moved, one session to a token; a
//! session gone or another person's writing nothing; a token forgotten by its session or by its
//! value; the targets of a notification, the person's switch, language and the tokens of their
//! live sessions alone, each bound of a session's lifetime judged as identity judges it; the prune,
//! their exact negation; a write that meets another of the same token, or the purge of its
//! session, while it waits; the CHECK on a token's length; and every failure the one code of an
//! outage, which never quotes a token. And the notifications taken whose receipt is still to be read
//! (BAR-57 plan R11): kept with their session, read by age, forgotten, and what a receipt deletes.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    DatabaseUrl, DeviceTokenRepository, Pools, PushTicketRepository, SettingsRepository, migrate,
};
use barras_identity::domain::session::SessionLifetimes;
use barras_kernel::{AppError, SessionId, UserId};
use barras_settings::domain::language::Language;
use barras_settings::domain::notification_kind::NotificationKind;
use barras_settings::domain::push_ticket::{PushTicket, PushTicketId};
use barras_settings::domain::push_token::PushToken;
use barras_settings::ports::{
    DeviceTokenStore, PushTicketStore, SessionToken, SettingsStore, Targets,
};
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

struct Stored {
    container: PostgresContainer,
    tokens: DeviceTokenRepository,
    tickets: PushTicketRepository,
    settings: SettingsRepository,
}

/// A session's row: its person, its token and the time it was written.
type Row = (Uuid, String, OffsetDateTime);

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        Self {
            tokens: DeviceTokenRepository::new(&pools, SessionLifetimes::STANDARD),
            tickets: PushTicketRepository::new(&pools),
            settings: SettingsRepository::new(&pools),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    async fn user(&self, n: u128) -> UserId {
        let id = Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0000 + n);
        sqlx::query(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ($1, $2, 'trader', now())",
        )
        .bind(id)
        .bind(format!("person{n}@example.com"))
        .execute(&mut self.connect().await)
        .await
        .unwrap();
        UserId::from_uuid(id)
    }

    /// A session of the person's that started and was last used at the times given.
    async fn session_at(
        &self,
        user: UserId,
        created_at: OffsetDateTime,
        last_used_at: OffsetDateTime,
    ) -> SessionId {
        let session = SessionId::generate();
        sqlx::query(
            "INSERT INTO barras.sessions (id, user_id, created_at, last_used_at) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(session.as_uuid())
        .bind(user.as_uuid())
        .bind(created_at)
        .bind(last_used_at)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
        session
    }

    /// A session that started a day before `now()` and was used an hour before it: live.
    async fn session(&self, user: UserId) -> SessionId {
        self.session_at(user, now() - Duration::DAY, now() - Duration::HOUR)
            .await
    }

    /// Signs the session out, as identity does.
    async fn revoke(&self, session: SessionId) {
        sqlx::query(
            "UPDATE barras.sessions SET revoked_at = $2, revoked_reason = 'sign_out' \
             WHERE id = $1",
        )
        .bind(session.as_uuid())
        .bind(now() - Duration::MINUTE)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// Keeps `token(n)` for the session, at `now()`.
    async fn keep(&self, user: UserId, session: SessionId, n: u8) {
        self.tokens
            .keep(user, session, &token(n), now())
            .await
            .unwrap();
    }

    async fn row(&self, session: SessionId) -> Option<Row> {
        sqlx::query_as(
            "SELECT user_id, token, updated_at FROM barras.device_tokens WHERE session_id = $1",
        )
        .bind(session.as_uuid())
        .fetch_optional(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// The session's token, if it holds one.
    async fn token_of(&self, session: SessionId) -> Option<String> {
        self.row(session).await.map(|(_, token, _)| token)
    }

    async fn count(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM barras.device_tokens")
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// Commits `holder` once another statement waits for one of its locks, within 5 seconds.
    async fn commit_once_waited_for(&self, holder: Transaction<'_, Postgres>) {
        let mut watcher = self.connect().await;
        let waited = async {
            loop {
                let waiting: i64 =
                    sqlx::query_scalar("SELECT count(*) FROM pg_locks WHERE NOT granted")
                        .fetch_one(&mut watcher)
                        .await
                        .unwrap();
                if waiting > 0 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), waited)
            .await
            .expect("no statement waited for the transaction held");
        holder.commit().await.unwrap();
    }
}

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
}

fn token(n: u8) -> PushToken {
    PushToken::new(&format!("ExponentPushToken[token-{n}]")).unwrap()
}

fn text(n: u8) -> String {
    token(n).as_str().to_owned()
}

fn ticket(n: u8, session: SessionId, sent_at: OffsetDateTime) -> PushTicket {
    PushTicket {
        id: PushTicketId::new(&format!("ticket-{n}")).unwrap(),
        session,
        sent_at,
    }
}

#[tokio::test]
async fn a_token_is_kept_then_replaced_at_the_time_given() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let session = stored.session(user).await;

    stored.keep(user, session, 1).await;
    let later = now() + Duration::MINUTE;
    stored
        .tokens
        .keep(user, session, &token(2), later)
        .await
        .unwrap();

    let row = stored.row(session).await;
    assert_eq!(row, Some((user.as_uuid(), text(2), later)));
    assert_eq!(stored.count().await, 1);
}

#[tokio::test]
async fn a_token_moves_from_the_session_that_held_it() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let first = stored.session(user).await;
    let second = stored.session(user).await;
    stored.keep(user, first, 1).await;

    stored.keep(user, second, 1).await;

    assert_eq!(stored.token_of(first).await, None);
    assert_eq!(stored.token_of(second).await, Some(text(1)));
}

#[tokio::test]
async fn a_token_moves_onto_a_session_that_holds_one_already() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let first = stored.session(user).await;
    let second = stored.session(user).await;
    stored.keep(user, first, 1).await;
    stored.keep(user, second, 2).await;

    stored.keep(user, second, 1).await;

    assert_eq!(stored.token_of(first).await, None);
    assert_eq!(stored.token_of(second).await, Some(text(1)));
    assert_eq!(stored.count().await, 1);
}

#[tokio::test]
async fn the_session_of_another_person_writes_nothing() {
    let stored = Stored::start().await;
    let owner = stored.user(1).await;
    let other = stored.user(2).await;
    let owners = stored.session(owner).await;
    let others = stored.session(other).await;
    stored.keep(owner, owners, 1).await;
    stored.keep(other, others, 2).await;

    // The token another session holds stays there too: a write that writes nothing moves nothing.
    stored.keep(other, owners, 2).await;

    assert_eq!(stored.token_of(owners).await, Some(text(1)));
    assert_eq!(stored.token_of(others).await, Some(text(2)));
}

#[tokio::test]
async fn a_session_gone_writes_nothing() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let held = stored.session(user).await;
    stored.keep(user, held, 1).await;

    stored.keep(user, SessionId::generate(), 1).await;

    assert_eq!(stored.token_of(held).await, Some(text(1)));
    assert_eq!(stored.count().await, 1);
}

#[tokio::test]
async fn a_session_signed_out_but_not_deleted_still_keeps_its_token() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let session = stored.session(user).await;
    stored.revoke(session).await;

    stored.keep(user, session, 1).await;

    assert_eq!(stored.token_of(session).await, Some(text(1)));
}

#[tokio::test]
async fn forget_deletes_the_token_of_the_persons_session_alone() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    let forgotten = stored.session(user).await;
    let kept = stored.session(user).await;
    stored.keep(user, forgotten, 1).await;
    stored.keep(user, kept, 2).await;

    stored.tokens.forget(user, forgotten).await.unwrap();
    stored.tokens.forget(user, forgotten).await.unwrap();
    stored.tokens.forget(other, kept).await.unwrap();

    assert_eq!(stored.token_of(forgotten).await, None);
    assert_eq!(stored.token_of(kept).await, Some(text(2)));
}

/// The sessions of one person on each side of every bound of its lifetime, each holding its own
/// token, and a live session of another person's.
struct Lifetimes {
    stored: Stored,
    user: UserId,
    /// The live sessions, by id, with the number of their token.
    live: Vec<(SessionId, u8)>,
    others: SessionId,
}

impl Lifetimes {
    async fn start() -> Self {
        let stored = Stored::start().await;
        let user = stored.user(1).await;
        let other = stored.user(2).await;
        let bounds = SessionLifetimes::STANDARD.live_after(now());
        let tick = Duration::microseconds(1);
        let started = now() - Duration::DAY;
        let used = now() - Duration::HOUR;
        let live = stored.session(user).await;
        let barely = stored
            .session_at(user, bounds.created_at + tick, bounds.last_used_at + tick)
            .await;
        let revoked = stored.session(user).await;
        stored.revoke(revoked).await;
        let idle = stored.session_at(user, started, bounds.last_used_at).await;
        let expired = stored.session_at(user, bounds.created_at, used).await;
        let others = stored.session(other).await;
        for (session, n) in [
            (live, 1),
            (barely, 2),
            (revoked, 3),
            (idle, 4),
            (expired, 5),
        ] {
            stored.keep(user, session, n).await;
        }
        stored.keep(other, others, 6).await;
        let mut live = vec![(live, 1), (barely, 2)];
        live.sort();
        Self {
            stored,
            user,
            live,
            others,
        }
    }
}

#[tokio::test]
async fn the_targets_are_the_switch_the_language_and_the_tokens_of_live_sessions_alone() {
    let lifetimes = Lifetimes::start().await;
    let (stored, user) = (&lifetimes.stored, lifetimes.user);
    let settings = &stored.settings;
    settings
        .set_language(user, Some(Language::En), now())
        .await
        .unwrap();
    settings
        .set_notification(user, NotificationKind::News, false)
        .await
        .unwrap();

    let news = stored.tokens.targets(user, NotificationKind::News, now());
    let goals = stored.tokens.targets(user, NotificationKind::Goals, now());
    let (news, goals) = tokio::join!(news, goals);

    let target = |&(session, n): &(SessionId, u8)| SessionToken {
        session,
        token: token(n),
    };
    let tokens: Vec<SessionToken> = lifetimes.live.iter().map(target).collect();
    let expected = |choice| Targets {
        choice,
        language: Some(Language::En),
        tokens: tokens.clone(),
    };
    assert_eq!(news.unwrap(), expected(Some(false)));
    assert_eq!(goals.unwrap(), expected(None));
}

// An account with a thousand sessions makes one request of its notice, as any other.
#[tokio::test]
async fn the_targets_are_at_most_the_ten_sessions_used_last() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let mut kept = Vec::new();
    for n in 1..=12 {
        // The first two were used at the same time, before every other.
        let used = now() - Duration::hours(20 - i64::from(n.max(2)));
        let session = stored.session_at(user, now() - Duration::DAY, used).await;
        stored.keep(user, session, n).await;
        kept.push(session);
    }

    let targets = stored.tokens.targets(user, NotificationKind::Trends, now());

    let told: Vec<SessionId> = targets
        .await
        .unwrap()
        .tokens
        .iter()
        .map(|one| one.session)
        .collect();
    let mut expected = kept.split_off(2);
    expected.sort();
    assert_eq!(told, expected);
}

#[tokio::test]
async fn of_sessions_used_at_once_the_first_by_id_are_the_targets() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let mut sessions = Vec::new();
    for n in 1..=11 {
        sessions.push(stored.session(user).await);
        stored.keep(user, sessions[usize::from(n) - 1], n).await;
    }

    let targets = stored.tokens.targets(user, NotificationKind::Trends, now());

    let told: Vec<SessionId> = targets
        .await
        .unwrap()
        .tokens
        .iter()
        .map(|one| one.session)
        .collect();
    sessions.sort();
    assert_eq!(told, sessions[..10]);
}

#[tokio::test]
async fn a_person_with_nothing_has_no_targets() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    let targets = stored.tokens.targets(user, NotificationKind::Trends, now());

    assert_eq!(targets.await.unwrap(), Targets::default());
}

#[tokio::test]
async fn the_prune_deletes_the_tokens_of_the_revoked_the_idle_and_the_expired() {
    let lifetimes = Lifetimes::start().await;
    let stored = &lifetimes.stored;

    let pruned = stored.tokens.prune(now()).await.unwrap();

    assert_eq!(pruned, 3);
    let mut left: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT session_id, token FROM barras.device_tokens ORDER BY session_id")
            .fetch_all(&mut stored.connect().await)
            .await
            .unwrap();
    left.sort();
    let mut expected: Vec<(Uuid, String)> = lifetimes
        .live
        .iter()
        .map(|(session, n)| (session.as_uuid(), text(*n)))
        .chain([(lifetimes.others.as_uuid(), text(6))])
        .collect();
    expected.sort();
    assert_eq!(left, expected);
    assert_eq!(stored.tokens.prune(now()).await.unwrap(), 0);
}

#[tokio::test]
async fn forget_tokens_deletes_the_tokens_named_wherever_they_are() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    let first = stored.session(user).await;
    let second = stored.session(user).await;
    let others = stored.session(other).await;
    stored.keep(user, first, 1).await;
    stored.keep(user, second, 2).await;
    stored.keep(other, others, 3).await;

    let named = [token(1), token(3), token(9)];
    let deleted = stored.tokens.forget_tokens(&named).await.unwrap();

    assert_eq!(deleted, 2);
    assert_eq!(stored.token_of(first).await, None);
    assert_eq!(stored.token_of(second).await, Some(text(2)));
    assert_eq!(stored.token_of(others).await, None);
    assert_eq!(stored.tokens.forget_tokens(&[]).await.unwrap(), 0);
}

#[tokio::test]
async fn a_write_that_waits_for_another_of_the_same_token_moves_it_once_it_commits() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let waiting = stored.session(user).await;
    let first = stored.session(user).await;
    // Another session's write of the token, not yet committed: the unique index makes the keep
    // wait for it, then fails it with 23505 once it commits, and the keep tries once more (R5).
    let mut connection = stored.connect().await;
    let mut holder = connection.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(first.as_uuid())
    .bind(user.as_uuid())
    .bind(text(1))
    .bind(now())
    .execute(&mut *holder)
    .await
    .unwrap();

    let moved = token(1);
    let keep = stored.tokens.keep(user, waiting, &moved, now());
    let (kept, ()) = tokio::join!(keep, stored.commit_once_waited_for(holder));

    kept.unwrap();
    assert_eq!(stored.token_of(waiting).await, Some(text(1)));
    assert_eq!(stored.token_of(first).await, None);
}

#[tokio::test]
async fn a_session_deleted_while_its_token_is_written_is_an_outage_that_writes_nothing() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let session = stored.session(user).await;
    // A purge's delete of the session, not yet committed: the keep reads the session, then its
    // foreign key waits for the delete and fails with 23503 once it commits (R4).
    let mut connection = stored.connect().await;
    let mut holder = connection.begin().await.unwrap();
    sqlx::query("DELETE FROM barras.sessions WHERE id = $1")
        .bind(session.as_uuid())
        .execute(&mut *holder)
        .await
        .unwrap();

    let written = token(1);
    let keep = stored.tokens.keep(user, session, &written, now());
    let (kept, ()) = tokio::join!(keep, stored.commit_once_waited_for(holder));

    assert_eq!(kept.unwrap_err().code(), "SETTINGS_UNAVAILABLE");
    assert_eq!(stored.count().await, 0);
}

#[tokio::test]
async fn a_token_longer_than_a_push_token_is_refused_by_its_check() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let session = stored.session(user).await;
    let insert = |token: String| {
        sqlx::query(
            "INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at) \
             VALUES ($1, $2, $3, now())",
        )
        .bind(session.as_uuid())
        .bind(user.as_uuid())
        .bind(token)
    };
    let longest = format!("ExponentPushToken[{}]", "a".repeat(200 - 19));
    PushToken::new(&longest).unwrap();
    let too_long = format!("ExponentPushToken[{}]", "a".repeat(201 - 19));
    PushToken::new(&too_long).unwrap_err();

    let refused = insert(too_long)
        .execute(&mut stored.connect().await)
        .await
        .unwrap_err();
    insert(longest)
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    let refusal = refused.as_database_error().unwrap();
    assert_eq!(refusal.code().as_deref(), Some("23514"));
    assert_eq!(
        refusal.constraint(),
        Some("device_tokens_token_length_check")
    );
}

#[tokio::test]
async fn a_row_that_holds_no_push_token_is_an_outage_that_never_quotes_it() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let session = stored.session(user).await;
    sqlx::query(
        "INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at) \
         VALUES ($1, $2, 'not-a-push-token', now())",
    )
    .bind(session.as_uuid())
    .bind(user.as_uuid())
    .execute(&mut stored.connect().await)
    .await
    .unwrap();

    let error = stored
        .tokens
        .targets(user, NotificationKind::News, now())
        .await
        .unwrap_err();

    assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
    let cause = std::error::Error::source(&error).map(ToString::to_string);
    assert_eq!(
        cause.as_deref(),
        Some("a row of barras.device_tokens cannot be read")
    );
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage_for_every_method() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
    let tokens = DeviceTokenRepository::new(&pools, SessionLifetimes::STANDARD);
    let user = UserId::from_uuid(Uuid::from_u128(1));
    let session = SessionId::from_uuid(Uuid::from_u128(2));
    let named = [token(1)];
    let sent = [ticket(1, session, now())];

    let (keep, forget, targets, forget_tokens, unchanged, prune) = tokio::join!(
        tokens.keep(user, session, &named[0], now()),
        tokens.forget(user, session),
        tokens.targets(user, NotificationKind::News, now()),
        tokens.forget_tokens(&named),
        tokens.forget_unchanged(&sent),
        tokens.prune(now()),
    );
    let tickets = PushTicketRepository::new(&pools);
    let (kept, due, forgotten, old) = tokio::join!(
        tickets.keep(&sent),
        tickets.due(now(), None, 1),
        tickets.forget(&sent),
        tickets.prune(now()),
    );

    let codes = [
        keep.unwrap_err().code(),
        forget.unwrap_err().code(),
        targets.unwrap_err().code(),
        forget_tokens.unwrap_err().code(),
        unchanged.unwrap_err().code(),
        prune.unwrap_err().code(),
        kept.unwrap_err().code(),
        due.unwrap_err().code(),
        forgotten.unwrap_err().code(),
        old.unwrap_err().code(),
    ];
    assert_eq!(codes, ["SETTINGS_UNAVAILABLE"; 10]);
}

#[tokio::test]
async fn the_tickets_are_read_by_their_age_page_after_page_and_forgotten() {
    let stored = Stored::start().await;
    let session = stored.session(stored.user(1).await).await;
    let minutes = |count| now() - Duration::minutes(count);
    let [oldest, one, other, newest] =
        [(4, 30), (1, 20), (2, 20), (3, 10)].map(|(n, age)| ticket(n, session, minutes(age)));
    let all = [&newest, &other, &one, &oldest].map(Clone::clone);
    stored.tickets.keep(&all).await.unwrap();
    // An id answered twice is one ticket, and no failure.
    stored.tickets.keep(&all[..1]).await.unwrap();

    let due = stored.tickets.due(minutes(20), None, 2).await.unwrap();
    assert_eq!(due, [oldest.clone(), one.clone()]);
    let rest = stored
        .tickets
        .due(minutes(20), Some(&one), 2)
        .await
        .unwrap();
    assert_eq!(rest, std::slice::from_ref(&other));

    stored.tickets.forget(&[one, newest.clone()]).await.unwrap();
    let left = stored.tickets.due(now(), None, 9).await.unwrap();
    assert_eq!(left, [oldest, other.clone()]);
    assert_eq!(stored.tickets.prune(minutes(21)).await.unwrap(), 1);
    assert_eq!(stored.tickets.due(now(), None, 9).await.unwrap(), [other]);
    assert_eq!(stored.tickets.prune(minutes(20)).await.unwrap(), 1);
}

#[tokio::test]
async fn a_ticket_of_a_session_gone_or_that_a_deletion_holds_is_passed_over_without_a_wait() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let [live, held] = [stored.session(user).await, stored.session(user).await];
    let mut purge = stored.connect().await;
    let mut purge = purge.begin().await.unwrap();
    sqlx::query("DELETE FROM barras.sessions WHERE id = $1")
        .bind(held.as_uuid())
        .execute(&mut *purge)
        .await
        .unwrap();
    let kept = ticket(1, live, now());
    let gone = ticket(2, SessionId::generate(), now());

    let sent = [gone, ticket(3, held, now()), kept.clone()];
    stored.tickets.keep(&sent).await.unwrap();

    purge.rollback().await.unwrap();
    assert_eq!(stored.tickets.due(now(), None, 9).await.unwrap(), [kept]);
}

// The purge of an account holds the tickets of its sessions.
#[tokio::test]
async fn a_ticket_that_another_transaction_holds_is_neither_forgotten_nor_pruned_nor_waited_for() {
    let stored = Stored::start().await;
    let session = stored.session(stored.user(1).await).await;
    let [held, read, old] = [1, 2, 3].map(|n| ticket(n, session, now()));
    let sent = [held.clone(), read.clone(), old];
    stored.tickets.keep(&sent).await.unwrap();
    let mut purge = stored.connect().await;
    let mut purge = purge.begin().await.unwrap();
    sqlx::query("DELETE FROM barras.push_tickets WHERE id = $1")
        .bind(held.id.as_str())
        .execute(&mut *purge)
        .await
        .unwrap();

    let named = [held.clone(), read];
    let done = async {
        stored.tickets.forget(&named).await.unwrap();
        stored.tickets.prune(now()).await.unwrap()
    };
    // Wide, so that a slow machine passes: the lock is held until after it, however long it is.
    let pruned = tokio::time::timeout(std::time::Duration::from_secs(30), done).await;

    purge.rollback().await.unwrap();
    assert_eq!(pruned.expect("it waited for the purge"), 1);
    assert_eq!(stored.tickets.due(now(), None, 9).await.unwrap(), [held]);
}

#[tokio::test]
async fn a_receipt_deletes_the_token_its_message_went_to_and_no_later_one() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let [gone, back, held, other] = [
        stored.session(user).await,
        stored.session(user).await,
        stored.session(user).await,
        stored.session(user).await,
    ];
    for (n, session) in (1..).zip([gone, back, held, other]) {
        stored.keep(user, session, n).await;
    }
    let tick = Duration::microseconds(1);
    let mut writer = stored.connect().await;
    let mut writer = writer.begin().await.unwrap();
    sqlx::query("UPDATE barras.device_tokens SET updated_at = now() WHERE session_id = $1")
        .bind(held.as_uuid())
        .execute(&mut *writer)
        .await
        .unwrap();

    let sent = [
        ticket(1, gone, now()),
        ticket(2, back, now() - tick),
        ticket(3, held, now()),
    ];
    let deleted = stored.tokens.forget_unchanged(&sent).await.unwrap();

    writer.rollback().await.unwrap();
    assert_eq!(deleted, 1);
    assert_eq!(stored.token_of(gone).await, None);
    for (n, session) in (2..).zip([back, held, other]) {
        assert_eq!(stored.token_of(session).await, Some(text(n)));
    }
}
