//! A write dropped while it waits for Postgres, as a request's is when its app closes the
//! connection or its time runs out, against a real one: whatever wait it is dropped at, the
//! connection it held goes back to the pool outside any transaction, so the next write that is
//! answered as saved is saved. The driver sees to it, so this guards each change of its version:
//! sqlx 0.9.0 lost that write. A deletion's request, its cancel and its purge, each a transaction
//! that locks the person's row, are dropped the same way: each is whole or absent (BAR-112 plan
//! S15).
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    AccountRepository, DatabaseUrl, DeletionRepository, OnboardingRepository, Pools,
    SettingsRepository, migrate,
};
use barras_identity::domain::consent::ConsentVersion;
use barras_identity::domain::digests::{RetentionDigest, TokenHash};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::session::{Asker, SessionLifetimes};
use barras_identity::ports::{AccountStore, DeletionStore, PurgeStore};
use barras_identity::testing::unnamed;
use barras_kernel::{Currency, PersonName, UserId};
use barras_settings::ports::{OnboardingStore, SettingsStore};
use barras_testkit::{PostgresContainer, dropped_at_wait};
use sqlx::{Connection, PgConnection};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const LIFETIMES: SessionLifetimes = SessionLifetimes::STANDARD;

/// An account with nothing else, the `n`-th.
async fn user(connection: &mut PgConnection, n: usize) -> UserId {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO barras.users (id, email, role, created_at) VALUES ($1, $2, 'trader', now())",
    )
    .bind(id)
    .bind(format!("person{n}@example.com"))
    .execute(connection)
    .await
    .unwrap();
    UserId::from_uuid(id)
}

/// The currency the person's row holds, as `connection` sees it; `None` without a row.
async fn saved_currency(connection: &mut PgConnection, user: UserId) -> Option<String> {
    sqlx::query_scalar("SELECT display_currency FROM barras.user_settings WHERE user_id = $1")
        .bind(user.as_uuid())
        .fetch_optional(connection)
        .await
        .unwrap()
        .flatten()
}

/// The write dropped opens a transaction; the one after it is a statement alone, which a
/// transaction left open would take in and never commit. A person and a pool of their own for each
/// wait, so that nothing a drop leaves behind reaches the next.
#[tokio::test]
async fn a_write_dropped_wherever_it_waits_never_takes_the_next_one_with_it() {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    migrate(&url).await.unwrap();
    let mut outside = PgConnection::connect(container.url()).await.unwrap();
    // Through the relay, so that no answer is there before the write waits for it.
    let url = DatabaseUrl::parse(&container.same_thread_url().await).unwrap();
    let now = OffsetDateTime::now_utc();

    let mut waits = 0;
    loop {
        waits += 1;
        let person = user(&mut outside, waits).await;
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(1).unwrap());
        let settings = SettingsRepository::new(&pools);
        let onboarding = OnboardingRepository::new(&pools);
        // Opens the pool's one connection, so that the waits counted are the write's own.
        settings.read(person).await.unwrap();

        let finished = dropped_at_wait(waits, onboarding.mark_named(person, now)).await;
        settings
            .set_display_currency(person, Some(Currency::USD), now)
            .await
            .unwrap_or_else(|error| panic!("dropped at wait {waits}: {error:?}"));

        let saved = saved_currency(&mut outside, person).await;
        assert_eq!(saved.as_deref(), Some("USD"), "dropped at wait {waits}");
        if finished {
            break;
        }
    }
    // Nine round trips, each with a wait at least: the pool's check of the connection, the
    // `BEGIN`, two for each of the three statements, prepared and then run, and the `COMMIT`.
    assert!(waits > 9, "the write finished at wait {waits}");
}

/// An instant after draft-1's publication, which a sign-up accepts.
fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + seconds).unwrap()
}

/// The `n`-th refresh token, which starts the `n`-th session of the test.
fn token(n: usize) -> TokenHash {
    TokenHash::from_bytes([u8::try_from(n).unwrap(); 32])
}

/// A database of the test's own with every migration applied: a connection from outside, the
/// stores on a pool that reaches it straight, and the URL that reaches it through the relay.
struct Database {
    /// Held, so that the database lives as long as the test.
    _container: PostgresContainer,
    outside: PgConnection,
    accounts: AccountRepository,
    deletions: DeletionRepository,
    relayed: DatabaseUrl,
}

impl Database {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let outside = PgConnection::connect(container.url()).await.unwrap();
        let direct = Pools::new("barras-api", &url, &url, NonZeroU32::new(2).unwrap());
        // Through the relay, so that no answer is there before the write waits for it.
        let relayed = DatabaseUrl::parse(&container.same_thread_url().await).unwrap();
        Self {
            _container: container,
            outside,
            accounts: AccountRepository::new(&direct),
            deletions: DeletionRepository::new(&direct),
            relayed,
        }
    }

    /// Signs the `n`-th person up or in at `at(0)`, starting a session with `token(first)`.
    async fn sign_in(&self, n: usize, first: usize) -> Asker {
        let address = EmailAddress::parse(&format!("person{n}@example.com")).unwrap();
        let consent = ConsentVersion::parse("draft-1").unwrap();
        let signed = self
            .accounts
            .sign_up_or_in(&address, &consent, unnamed(token(first)), at(0))
            .await
            .unwrap();
        Asker {
            user: signed.account.id,
            session: signed.session,
        }
    }

    /// The stores on a pool of their own, of one connection through the relay, opened by a read
    /// so that the waits counted are the write's own.
    async fn opened(&self, user: UserId) -> (AccountRepository, DeletionRepository) {
        let pools = Pools::new(
            "barras-api",
            &self.relayed,
            &self.relayed,
            NonZeroU32::new(1).unwrap(),
        );
        let accounts = AccountRepository::new(&pools);
        accounts.me(user).await.unwrap();
        (accounts, DeletionRepository::new(&pools))
    }

    /// How many deletions of `user` are pending, and how many of their sessions a deletion ended,
    /// as seen from outside.
    async fn deletion_of(&mut self, user: UserId) -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM barras.account_deletions \
                     WHERE user_id = $1 AND completed_at IS NULL), \
                    (SELECT count(*) FROM barras.sessions \
                     WHERE user_id = $1 AND revoked_reason = 'account_deletion')",
        )
        .bind(user.as_uuid())
        .fetch_one(&mut self.outside)
        .await
        .unwrap()
    }

    /// What is left of `user`, as seen from outside: their row, their pending deletion, their
    /// completed one and the consents kept of them.
    async fn purged(&mut self, user: UserId) -> (i64, i64, i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM barras.users WHERE id = $1), \
                    (SELECT count(*) FROM barras.account_deletions \
                     WHERE user_id = $1 AND completed_at IS NULL), \
                    (SELECT count(*) FROM barras.account_deletions \
                     WHERE user_id = $1 AND completed_at IS NOT NULL), \
                    (SELECT count(*) FROM barras.retained_consents WHERE user_id = $1)",
        )
        .bind(user.as_uuid())
        .fetch_one(&mut self.outside)
        .await
        .unwrap()
    }

    /// Names the person on the pool the dropped write held, a statement alone, which a transaction
    /// left open would take in and never commit; then reads the name from outside.
    async fn name_after_the_drop(
        &mut self,
        accounts: &AccountRepository,
        user: UserId,
        waits: usize,
    ) -> Option<String> {
        let name = PersonName::parse("Ana").unwrap();
        let named = accounts.set_details(user, &name, None).await;
        assert!(named.is_ok(), "dropped at wait {waits}: {named:?}");
        sqlx::query_scalar("SELECT name FROM barras.users WHERE id = $1")
            .bind(user.as_uuid())
            .fetch_one(&mut self.outside)
            .await
            .unwrap()
    }
}

/// When a deletion asked for at `at(60)` is due.
fn due_at() -> OffsetDateTime {
    at(0) + Duration::days(30)
}

#[tokio::test]
async fn a_deletion_s_request_dropped_wherever_it_waits_is_whole_or_absent() {
    let mut database = Database::start().await;
    let digest = RetentionDigest::from_bytes([1; 32]);

    let mut waits = 0;
    loop {
        waits += 1;
        let person = database.sign_in(waits, 2 * waits).await;
        database.sign_in(waits, 2 * waits + 1).await;
        let (accounts, deletions) = database.opened(person.user).await;

        let request = deletions.request(person, digest, due_at(), at(60), LIFETIMES);
        let finished = dropped_at_wait(waits, request).await;
        let name = database
            .name_after_the_drop(&accounts, person.user, waits)
            .await;

        assert_eq!(name.as_deref(), Some("Ana"), "dropped at wait {waits}");
        // Nothing, or the row and both sessions ended.
        let written = database.deletion_of(person.user).await;
        let whole: &[(i64, i64)] = if finished {
            &[(1, 2)]
        } else {
            &[(0, 0), (1, 2)]
        };
        assert!(
            whole.contains(&written),
            "dropped at wait {waits}: {written:?}"
        );
        if finished {
            break;
        }
    }
    // Fifteen round trips, each with a wait at least: the pool's check of the connection, the
    // `BEGIN`, two for each of its six statements, prepared and then run, and the `COMMIT`.
    assert!(waits > 15, "the request finished at wait {waits}");
}

#[tokio::test]
async fn a_deletion_s_cancel_dropped_wherever_it_waits_is_whole_or_absent() {
    let mut database = Database::start().await;
    let digest = RetentionDigest::from_bytes([1; 32]);

    let mut waits = 0;
    loop {
        waits += 1;
        let first = database.sign_in(waits, 2 * waits).await;
        let request = database
            .deletions
            .request(first, digest, due_at(), at(60), LIFETIMES);
        request.await.unwrap();
        // The request ended the first session: the cancel comes from a new one.
        let person = database.sign_in(waits, 2 * waits + 1).await;
        let (accounts, deletions) = database.opened(person.user).await;

        let cancel = deletions.cancel(person, at(120), LIFETIMES);
        let finished = dropped_at_wait(waits, cancel).await;
        let name = database
            .name_after_the_drop(&accounts, person.user, waits)
            .await;

        assert_eq!(name.as_deref(), Some("Ana"), "dropped at wait {waits}");
        let (pending, _) = database.deletion_of(person.user).await;
        let whole: &[i64] = if finished { &[0] } else { &[0, 1] };
        assert!(
            whole.contains(&pending),
            "dropped at wait {waits}: {pending}"
        );
        if finished {
            break;
        }
    }
    // Nine round trips: the check, the `BEGIN`, two for each of its three statements and the
    // `COMMIT`.
    assert!(waits > 9, "the cancel finished at wait {waits}");
}

#[tokio::test]
async fn a_purge_dropped_wherever_it_waits_is_whole_or_absent() {
    let mut database = Database::start().await;
    let digest = RetentionDigest::from_bytes([1; 32]);

    let mut waits = 0;
    loop {
        waits += 1;
        let person = database.sign_in(waits, 2 * waits).await;
        let request = database
            .deletions
            .request(person, digest, due_at(), at(60), LIFETIMES);
        request.await.unwrap();
        // The person goes: the write after the drop names someone else.
        let bystander = database.sign_in(100 + waits, 2 * waits + 1).await;
        let (accounts, deletions) = database.opened(bystander.user).await;

        let purge = deletions.purge(person.user, due_at());
        let finished = dropped_at_wait(waits, purge).await;
        let name = database
            .name_after_the_drop(&accounts, bystander.user, waits)
            .await;

        assert_eq!(name.as_deref(), Some("Ana"), "dropped at wait {waits}");
        // The person and their deletion pending, or nothing of them but the deletion completed
        // and the consent kept.
        let left = database.purged(person.user).await;
        let whole: &[(i64, i64, i64, i64)] = if finished {
            &[(0, 0, 1, 1)]
        } else {
            &[(1, 1, 0, 0), (0, 0, 1, 1)]
        };
        assert!(whole.contains(&left), "dropped at wait {waits}: {left:?}");
        if finished {
            break;
        }
    }
    // Fifteen round trips: the check, the `BEGIN`, two for each of its six statements and the
    // `COMMIT`.
    assert!(waits > 15, "the purge finished at wait {waits}");
}
