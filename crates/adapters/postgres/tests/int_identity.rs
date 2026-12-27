//! What identity keeps in Postgres, against a real one in a container of each test's own: the
//! consent published last, a sign-up or sign-in with its first session, by an email code or by a
//! provider's identity, linked or created; an account and its consent, the list of the consents a
//! person gave, and the rotation of refresh tokens, with its grace, its reuse and its ends; the list of a person's sessions and the closing
//! of them from a live one; the passkeys, registered from a live session up to their limit and
//! signed in with; the deletion of an account, asked for, made again, cancelled and kept, and the
//! job's reads, its warning and its purge of a person whole; each step whole, under two callers at
//! once too, a purge and the capital snapshots' batch, a sign-in or a refresh among them; every failure the one code of an outage; and the use cases
//! run over the repositories, from a code sent to a session signed out.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;

use barras_adapter_postgres::{
    AccountRepository, CapitalSnapshotRepository, ConsentRepository, DatabaseUrl,
    DeletionRepository, PasskeyRepository, Pools, SessionRepository, migrate, seed,
};
use barras_capital::ports::{SnapshotBatch, SnapshotStore};
use barras_identity::application::{
    AcceptConsent, AcceptConsentInput, GetMe, RefreshSession, RequestEmailCode,
    RequestEmailCodeInput, SignOut, VerifyEmailCode, VerifyEmailCodeInput,
};
use barras_identity::domain::consent::{AcceptedConsent, ConsentVersion};
use barras_identity::domain::deletion;
use barras_identity::domain::device_name::DeviceName;
use barras_identity::domain::digests::{RetentionDigest, TokenHash};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::passkey::{
    CredentialId, HeldPasskey, NewPasskey, PasskeyId, PasskeyRecord, Registration,
    RegistrationContext, StoredPasskey,
};
use barras_identity::domain::provider::Provider;
use barras_identity::domain::provider_identity::ProviderIdentity;
use barras_identity::domain::session::{
    Asker, LISTED_SESSIONS, LiveSession, NewSession, Session, SessionLifetimes,
};
use barras_identity::ports::{
    AccountStore, ConsentCatalog, DeletionStore, DueDeletion, PasskeyStore, Purge, PurgeStore,
    Refreshed, Requested, RetainedConsent, RetainedProof, Rotated, SessionStore, SignedUpOrIn,
    UnwarnedDeletion, Warned,
};
use barras_identity::testing::{Fakes, PEER, unnamed};
use barras_kernel::{AppError, PersonName, PhoneNumber, Role, SessionId, UserId};
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection};
use time::macros::date;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

const LIFETIMES: SessionLifetimes = SessionLifetimes::STANDARD;

/// An instant of the test, `seconds` after a fixed one, after draft-1's publication.
fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + seconds).unwrap()
}

fn token(n: u8) -> TokenHash {
    TokenHash::from_bytes([n; 32])
}

fn email(text: &str) -> EmailAddress {
    EmailAddress::parse(text).unwrap()
}

fn version(text: &str) -> ConsentVersion {
    ConsentVersion::parse(text).unwrap()
}

/// A provider's identity whose address, when it has one, the provider calls verified.
fn verified(provider: Provider, subject: &str, address: Option<&str>) -> ProviderIdentity {
    ProviderIdentity {
        provider,
        subject: subject.to_owned(),
        email: address.map(str::to_owned),
        email_verified: address.is_some(),
        hosted_domain: None,
    }
}

fn apple(subject: &str, address: Option<&str>) -> ProviderIdentity {
    verified(Provider::Apple, subject, address)
}

fn google(subject: &str, address: Option<&str>) -> ProviderIdentity {
    verified(Provider::Google, subject, address)
}

fn credential(n: u8) -> CredentialId {
    CredentialId::new(vec![n; 16]).unwrap()
}

/// A record as the passkey library writes one, spelled as jsonb hands it back: Postgres keeps
/// the JSON value, not its bytes, and the library reads the value (BAR-95 plan R11).
fn record(counter: u32) -> PasskeyRecord {
    PasskeyRecord::new(format!(r#"{{"key": "k1", "counter": {counter}}}"#)).unwrap()
}

fn passkey(n: u8) -> NewPasskey {
    NewPasskey {
        credential_id: credential(n),
        record: record(0),
    }
}

/// `user`, asking from `session`.
fn asker(user: UserId, session: Uuid) -> Asker {
    Asker {
        user,
        session: SessionId::from_uuid(session),
    }
}

/// What a presentation that must rotate its token answered.
fn rotated(answer: Result<Refreshed, IdentityError>) -> Rotated {
    match answer.unwrap() {
        Refreshed::Rotated(rotated) => Some(rotated),
        Refreshed::Refused | Refreshed::Reused(_) => None,
    }
    .expect("the token rotates")
}

/// The answer to a presentation that ended `session` for reuse.
fn reused(session: Uuid) -> Refreshed {
    Refreshed::Reused(SessionId::from_uuid(session))
}

/// The ids of the sessions listed, in the list's order.
fn ids(listed: &[LiveSession]) -> Vec<Uuid> {
    listed.iter().map(|session| session.id.as_uuid()).collect()
}

/// The digest of an address under the retention key, the `n`-th.
fn digest(n: u8) -> RetentionDigest {
    RetentionDigest::from_bytes([n; 32])
}

/// `days` after `at(0)`, when a deletion is due.
fn due(days: i64) -> OffsetDateTime {
    at(0) + Duration::days(days)
}

/// A pending deletion as `pending_of` reads it: its id, its digest, its request, when it is due
/// and its warning.
type PendingRow = (
    Uuid,
    Vec<u8>,
    OffsetDateTime,
    OffsetDateTime,
    Option<OffsetDateTime>,
);

/// A row of `barras.user_identities` as `identities_of` reads it.
fn held_by(provider: &str, user: UserId, address: &str) -> (String, Uuid, String) {
    (provider.to_owned(), user.as_uuid(), address.to_owned())
}

/// A Postgres of the test's own with every migration applied, and identity's repositories on it.
struct Identity {
    container: PostgresContainer,
    accounts: AccountRepository,
    sessions: SessionRepository,
    consents: ConsentRepository,
    passkeys: PasskeyRepository,
    deletions: DeletionRepository,
    snapshots: CapitalSnapshotRepository,
}

impl Identity {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        Self {
            accounts: AccountRepository::new(&pools),
            sessions: SessionRepository::new(&pools),
            consents: ConsentRepository::new(&pools),
            passkeys: PasskeyRepository::new(&pools),
            deletions: DeletionRepository::new(&pools),
            snapshots: CapitalSnapshotRepository::new(&pools),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// Deletes `user` with every row that names them, as the deletion of an account will.
    async fn delete_person(&self, user: UserId) {
        let mut connection = self.connect().await;
        for statement in [
            "DELETE FROM barras.refresh_tokens WHERE session_id IN \
             (SELECT id FROM barras.sessions WHERE user_id = $1)",
            "DELETE FROM barras.sessions WHERE user_id = $1",
            "DELETE FROM barras.user_identities WHERE user_id = $1",
            "DELETE FROM barras.user_consents WHERE user_id = $1",
            "DELETE FROM barras.passkeys WHERE user_id = $1",
            "DELETE FROM barras.users WHERE id = $1",
        ] {
            sqlx::query(statement)
                .bind(user.as_uuid())
                .execute(&mut connection)
                .await
                .unwrap();
        }
    }

    /// Publishes draft-2 a day after draft-1, as a migration would.
    async fn publish_draft_2(&self) {
        sqlx::query(
            "INSERT INTO barras.consent_versions (id, kind, name, text, text_sha256, published_at) \
             SELECT gen_random_uuid(), 'data_processing', 'draft-2', 'draft two', \
                    sha256(convert_to('draft two', 'UTF8')), published_at + interval '1 day' \
             FROM barras.consent_versions WHERE name = 'draft-1'",
        )
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// The consents `user` accepted, each as its version, its text, the second of `at` it was
    /// accepted at and whether it is the current one, which the account must agree with.
    async fn consents_of(&self, user: UserId) -> Vec<(String, String, i64, bool)> {
        let listed = self.accounts.consents(user).await.unwrap();
        let me = self.accounts.me(user).await.unwrap();
        let current: Vec<_> = listed.iter().filter(|consent| consent.current).collect();
        assert_eq!(current.len(), usize::from(me.consent_current));
        assert!(current.iter().all(|it| it.version == me.consent_version));
        listed
            .into_iter()
            .map(|consent| {
                let AcceptedConsent {
                    version,
                    text,
                    accepted_at,
                    current,
                } = consent;
                let second = (accepted_at - at(0)).whole_seconds();
                (version.as_str().to_owned(), text, second, current)
            })
            .collect()
    }

    /// The text `version` was published with.
    async fn text_of(&self, version: &str) -> String {
        sqlx::query_scalar("SELECT text FROM barras.consent_versions WHERE name = $1")
            .bind(version)
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// How many users, identities, acceptances and sessions there are, in that order.
    async fn rows(&self) -> [i64; 4] {
        [
            self.count("SELECT count(*) FROM barras.users").await,
            self.count("SELECT count(*) FROM barras.user_identities")
                .await,
            self.count("SELECT count(*) FROM barras.user_consents")
                .await,
            self.count("SELECT count(*) FROM barras.sessions").await,
        ]
    }

    /// The provider, the user and the address of each identity of `subject`, by provider.
    async fn identities_of(&self, subject: &str) -> Vec<(String, Uuid, String)> {
        sqlx::query_as(
            "SELECT provider, user_id, email FROM barras.user_identities \
             WHERE subject = $1 ORDER BY provider",
        )
        .bind(subject)
        .fetch_all(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// Returns once a statement of the database waits on a lock another transaction holds.
    async fn wait_for_a_lock(&self) {
        self.wait_for_locks(1).await;
    }

    /// Returns once `statements` statements of the database wait on locks.
    async fn wait_for_locks(&self, statements: i64) {
        let mut connection = self.connect().await;
        for polls in 0.. {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity WHERE wait_event_type = 'Lock'",
            )
            .fetch_one(&mut connection)
            .await
            .unwrap();
            if waiting >= statements {
                return;
            }
            assert!(
                polls < 1_000,
                "{statements} statements did not wait on locks within 10 seconds"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// Pools on the test's database whose read replica does not answer.
    fn pools_without_a_replica(&self) -> Pools {
        let replica = format!(
            "postgres://barras:secret@127.0.0.1:{}/barras",
            closed_port()
        );
        Pools::new(
            "barras-api",
            &DatabaseUrl::parse(self.container.url()).unwrap(),
            &DatabaseUrl::parse(&replica).unwrap(),
            NonZeroU32::new(1).unwrap(),
        )
    }

    /// The passkeys `user` holds.
    async fn passkeys_of(&self, user: UserId) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM barras.passkeys WHERE user_id = $1")
            .bind(user.as_uuid())
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// The passkey's `created_at` and `last_used_at`.
    async fn passkey_times(&self, passkey: PasskeyId) -> (OffsetDateTime, Option<OffsetDateTime>) {
        sqlx::query_as("SELECT created_at, last_used_at FROM barras.passkeys WHERE id = $1")
            .bind(passkey.as_uuid())
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// Signs `address` up or in at `at(0)`, and answers who asks from the session it starts.
    async fn asker(&self, address: &str, first: TokenHash) -> Asker {
        let (user, session) = self.sign_in(address, first, at(0)).await;
        asker(user, session)
    }

    /// Registers `passkey` for `asker` at `now`, on a device without a name.
    async fn try_register(
        &self,
        asker: Asker,
        passkey: &NewPasskey,
        now: OffsetDateTime,
    ) -> Result<Registration, IdentityError> {
        self.passkeys
            .register(asker, passkey, None, now, LIFETIMES)
            .await
    }

    /// Registers `passkey` for `asker` at `now`, and answers it as stored.
    async fn register(
        &self,
        asker: Asker,
        passkey: &NewPasskey,
        now: OffsetDateTime,
    ) -> StoredPasskey {
        self.try_register(asker, passkey, now).await.unwrap();
        self.passkeys
            .find(&passkey.credential_id)
            .await
            .unwrap()
            .unwrap()
    }

    /// The pending deletion of `user`, if they have one.
    async fn pending_of(&self, user: UserId) -> Option<PendingRow> {
        sqlx::query_as(
            "SELECT id, address_digest, requested_at, due_at, warned_at \
             FROM barras.account_deletions WHERE user_id = $1 AND completed_at IS NULL",
        )
        .bind(user.as_uuid())
        .fetch_optional(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// Writes a deletion of `user` under `digest`, requested at `at(0)` and due 30 days later,
    /// completed at `completed_at` when it is given, as the job will; answers its id.
    async fn write_deletion(
        &self,
        user: Uuid,
        digest: &[u8],
        completed_at: Option<OffsetDateTime>,
    ) -> Result<Uuid, sqlx::Error> {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO barras.account_deletions \
             (id, user_id, address_digest, requested_at, due_at, completed_at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(user)
        .bind(digest)
        .bind(at(0))
        .bind(due(30))
        .bind(completed_at)
        .execute(&mut self.connect().await)
        .await?;
        Ok(id)
    }

    /// Keeps that `user`, deleted, had accepted `version` at `accepted_at`, as the job will.
    async fn retain_consent(&self, user: Uuid, version: &str, accepted_at: OffsetDateTime) {
        sqlx::query(
            "INSERT INTO barras.retained_consents (user_id, consent_version_id, accepted_at) \
             SELECT $1, id, $3 FROM barras.consent_versions WHERE name = $2",
        )
        .bind(user)
        .bind(version)
        .bind(accepted_at)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// Asks, for `asker`, that their account be deleted at `due_at`, at `now`, under `digest(1)`.
    async fn request(
        &self,
        asker: Asker,
        due_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<Requested, IdentityError> {
        self.deletions
            .request(asker, digest(1), due_at, now, LIFETIMES)
            .await
    }

    /// The time and the reason of the session's revocation, if it has one.
    async fn revocation(&self, session: Uuid) -> (Option<OffsetDateTime>, Option<String>) {
        sqlx::query_as("SELECT revoked_at, revoked_reason FROM barras.sessions WHERE id = $1")
            .bind(session)
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    async fn last_used(&self, session: Uuid) -> OffsetDateTime {
        sqlx::query_scalar("SELECT last_used_at FROM barras.sessions WHERE id = $1")
            .bind(session)
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    async fn device_name(&self, session: Uuid) -> Option<String> {
        sqlx::query_scalar("SELECT device_name FROM barras.sessions WHERE id = $1")
            .bind(session)
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// The token's `replaced_at` and `replaced_by`.
    async fn token_row(&self, hash: TokenHash) -> (Option<OffsetDateTime>, Option<Vec<u8>>) {
        sqlx::query_as(
            "SELECT replaced_at, replaced_by FROM barras.refresh_tokens WHERE sha256 = $1",
        )
        .bind(hash.as_bytes().as_slice())
        .fetch_one(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// The hashes of the session's tokens that no token replaced.
    async fn live_tokens(&self, session: Uuid) -> Vec<Vec<u8>> {
        sqlx::query_scalar(
            "SELECT sha256 FROM barras.refresh_tokens WHERE session_id = $1 AND replaced_at IS NULL",
        )
        .bind(session)
        .fetch_all(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// Signs `address` up or in at `now` with draft-1, starting a session with `first`.
    async fn sign_in(
        &self,
        address: &str,
        first: TokenHash,
        now: OffsetDateTime,
    ) -> (UserId, Uuid) {
        let signed = self
            .accounts
            .sign_up_or_in(&email(address), &version("draft-1"), unnamed(first), now)
            .await
            .unwrap();
        (signed.account.id, signed.session.as_uuid())
    }

    /// Signs `person` up or in at `now` with draft-1, starting a session with `first`.
    async fn sign_in_with(
        &self,
        person: &ProviderIdentity,
        first: TokenHash,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        self.accounts
            .sign_in_with_provider(person, &version("draft-1"), unnamed(first), now)
            .await
    }

    /// Signs `address` up at `at(0)` with `token(n)` and gives them rows in every table of the
    /// deletion's path: a token replaced by `token(n + 1)`, an Apple identity, whose sign-in starts
    /// a session with `token(n + 2)`, passkey `n`, draft-2 accepted at `at(40)`, their settings and
    /// their capital.
    async fn everywhere(&self, address: &str, n: u8) -> Asker {
        let asker = self.asker(address, token(n)).await;
        self.sessions
            .rotate(token(n), token(n + 1), at(10), LIFETIMES)
            .await
            .unwrap();
        let by_apple = apple(&format!("001.{n}"), Some(address));
        self.sign_in_with(&by_apple, token(n + 2), at(20))
            .await
            .unwrap();
        self.register(asker, &passkey(n), at(30)).await;
        self.accounts
            .accept(asker.user, &version("draft-2"), at(40))
            .await
            .unwrap();
        let mut connection = self.connect().await;
        for statement in [
            "INSERT INTO barras.user_settings (user_id, created_at, updated_at) \
             VALUES ($1, now(), now())",
            "INSERT INTO barras.financial_profiles (user_id, created_at, updated_at) \
             VALUES ($1, now(), now())",
            "INSERT INTO barras.accounts \
                 (id, user_id, name, kind, currency, balance, created_at, updated_at) \
             VALUES (uuidv7(), $1, 'Ahorros', 'cash', 'COP', 0, now(), now())",
            "INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount) \
             VALUES ($1, '2026-12-18', 'bank', 'COP', 0)",
            "INSERT INTO barras.investments \
                 (id, user_id, name, class, institution, currency, quantity, value, created_at, \
                  updated_at) \
             VALUES (uuidv7(), $1, 'Inversión', 'crypto', 'binance', 'COP', 0, 0, now(), now())",
            "INSERT INTO barras.investment_movements \
                 (id, investment_id, user_id, kind, occurred_at, quantity, unit_price, created_at) \
             SELECT uuidv7(), id, user_id, 'buy', now(), 1, 10, now() \
             FROM barras.investments WHERE user_id = $1",
        ] {
            sqlx::query(statement)
                .bind(asker.user.as_uuid())
                .execute(&mut connection)
                .await
                .unwrap();
        }
        asker
    }

    /// How many rows `user` has in each table of `A_PERSON_S_ROWS`.
    async fn rows_of(&self, user: UserId) -> Vec<i64> {
        let mut connection = self.connect().await;
        let mut counts = Vec::new();
        for sql in A_PERSON_S_ROWS {
            let count: i64 = sqlx::query_scalar(sql)
                .bind(user.as_uuid())
                .fetch_one(&mut connection)
                .await
                .unwrap();
            counts.push(count);
        }
        counts
    }

    /// The consents `user` accepted, the oldest first.
    async fn accepted_by(&self, user: UserId) -> Vec<RetainedConsent> {
        let rows: Vec<(String, OffsetDateTime)> = sqlx::query_as(
            "SELECT v.name, c.accepted_at FROM barras.user_consents c \
             JOIN barras.consent_versions v ON v.id = c.consent_version_id \
             WHERE c.user_id = $1 ORDER BY c.accepted_at, v.name",
        )
        .bind(user.as_uuid())
        .fetch_all(&mut self.connect().await)
        .await
        .unwrap();
        rows.into_iter()
            .map(|(name, accepted_at)| RetainedConsent {
                version: version(&name),
                accepted_at,
            })
            .collect()
    }

    /// Writes a deletion of `user` under `digest(1)` with the times given, as a request, the job's
    /// warning and its purge would.
    async fn write_deletion_as(
        &self,
        user: UserId,
        requested_at: OffsetDateTime,
        due_at: OffsetDateTime,
        warned_at: Option<OffsetDateTime>,
        completed_at: Option<OffsetDateTime>,
    ) {
        sqlx::query(
            "INSERT INTO barras.account_deletions \
             (id, user_id, address_digest, requested_at, due_at, warned_at, completed_at) \
             VALUES (uuidv7(), $1, $2, $3, $4, $5, $6)",
        )
        .bind(user.as_uuid())
        .bind([1_u8; 32].as_slice())
        .bind(requested_at)
        .bind(due_at)
        .bind(warned_at)
        .bind(completed_at)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// Each deletion's person and when it completed, if it did.
    async fn deletion_rows(&self) -> Vec<(Uuid, Option<OffsetDateTime>)> {
        sqlx::query_as("SELECT user_id, completed_at FROM barras.account_deletions ORDER BY id")
            .fetch_all(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// Locks the pending deletion of `user` in the transaction of `connection`, so that whichever
    /// step reaches the row next waits for it.
    async fn hold_the_deletion(&self, connection: &mut PgConnection, user: UserId) {
        sqlx::query(
            "SELECT id FROM barras.account_deletions \
             WHERE user_id = $1 AND completed_at IS NULL FOR UPDATE",
        )
        .bind(user.as_uuid())
        .execute(connection)
        .await
        .unwrap();
    }

    /// Runs the purge of `user`, held on their deletion, so that it holds them and waits; then
    /// `step`, and releases the deletion once `step` waits too. Answers both.
    async fn purge_first<T>(
        &self,
        user: UserId,
        step: impl Future<Output = T>,
    ) -> (Result<Purge, IdentityError>, T) {
        let mut holder = self.connect().await;
        let mut held = holder.begin().await.unwrap();
        self.hold_the_deletion(&mut held, user).await;
        let both = async {
            tokio::join!(self.deletions.purge(user, due(30)), async {
                self.wait_for_a_lock().await;
                let release = async {
                    self.wait_for_locks(2).await;
                    held.rollback().await.unwrap();
                };
                tokio::join!(step, release).0
            })
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), both)
            .await
            .expect("neither waits without end")
    }

    /// Runs `step`, which waits on what `hold` locks in a transaction of the test's own; then the
    /// purge of `user`, and releases the lock once the purge has answered. Answers both.
    async fn purge_second<T>(
        &self,
        user: UserId,
        hold: &'static str,
        step: impl Future<Output = T>,
    ) -> (T, Result<Purge, IdentityError>) {
        let mut holder = self.connect().await;
        let mut held = holder.begin().await.unwrap();
        sqlx::query(hold).execute(&mut *held).await.unwrap();
        let both = async {
            tokio::join!(step, async {
                self.wait_for_a_lock().await;
                let purge = self.deletions.purge(user, due(30)).await;
                held.rollback().await.unwrap();
                purge
            })
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), both)
            .await
            .expect("neither waits without end")
    }
}

#[tokio::test]
async fn the_current_consent_is_the_one_published_last() {
    let identity = Identity::start().await;

    let first = identity.consents.current().await.unwrap();
    assert_eq!(first.version, version("draft-1"));
    assert!(!first.text.is_empty());

    identity.publish_draft_2().await;
    let second = identity.consents.current().await.unwrap();
    assert_eq!(second.version, version("draft-2"));
    assert_eq!(second.text, "draft two");
    assert_eq!(second.published_at, first.published_at + Duration::days(1));
}

#[tokio::test]
async fn the_demo_user_of_the_seeds_signs_in_as_an_account_that_exists() {
    let identity = Identity::start().await;
    let url = DatabaseUrl::parse(identity.container.url()).unwrap();
    let seeds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../seeds");

    seed(&url, &seeds).await.unwrap();
    seed(&url, &seeds).await.unwrap();
    let signed = identity
        .accounts
        .sign_up_or_in(
            &email("demo@barras.test"),
            &version("draft-1"),
            unnamed(token(1)),
            at(0),
        )
        .await
        .unwrap();

    assert!(!signed.new_user);
    assert_eq!(
        signed.account.id,
        UserId::from_uuid(Uuid::parse_str("01a26cb3-0000-7000-8000-00000000de30").unwrap())
    );
    assert_eq!(signed.account.role, Role::Trader);
    assert_eq!(signed.account.consent_version, version("draft-1"));
    assert!(signed.account.consent_current);
    assert_eq!(
        identity
            .count("SELECT count(*) FROM barras.user_consents")
            .await,
        1,
        "a second run of the seeds adds nothing, and a sign-in with the accepted version neither"
    );
}

#[tokio::test]
async fn the_seeds_keep_a_demo_user_who_signed_up_before_they_ran() {
    let identity = Identity::start().await;
    let url = DatabaseUrl::parse(identity.container.url()).unwrap();
    let seeds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../seeds");
    let demo = email("demo@barras.test");
    let first = identity
        .accounts
        .sign_up_or_in(&demo, &version("draft-1"), unnamed(token(1)), at(0))
        .await
        .unwrap();

    seed(&url, &seeds).await.unwrap();
    let again = identity
        .accounts
        .sign_up_or_in(&demo, &version("draft-1"), unnamed(token(2)), at(1))
        .await
        .unwrap();

    assert!(first.new_user);
    assert_eq!(again.account.id, first.account.id);
    assert_eq!(
        identity
            .count("SELECT count(*) FROM barras.user_consents")
            .await,
        1,
        "the seed adds no acceptance to the one the sign-up made"
    );
    let kept = identity.accounts.me(first.account.id).await.unwrap();
    assert_eq!(
        (kept.name, kept.phone),
        (None, None),
        "the seed names its own id alone, which this account does not hold"
    );
    assert_eq!(
        identity
            .count(
                "SELECT (SELECT count(*) FROM barras.users) \
                      + (SELECT count(*) FROM barras.user_settings) \
                      + (SELECT count(*) FROM barras.financial_profiles) \
                      + (SELECT count(*) FROM barras.accounts)"
            )
            .await,
        1,
        "the account keeps no settings, no profile and no money account, and the seed makes no \
         second user"
    );
}

#[tokio::test]
async fn a_first_sign_in_creates_the_account_and_a_later_one_starts_another_session() {
    let identity = Identity::start().await;
    let address = email("ana@example.com");
    let consent = version("draft-1");

    let first = identity
        .accounts
        .sign_up_or_in(&address, &consent, unnamed(token(1)), at(0))
        .await
        .unwrap();
    let second = identity
        .accounts
        .sign_up_or_in(&address, &consent, unnamed(token(2)), at(60))
        .await
        .unwrap();

    assert!(first.new_user);
    assert!(!second.new_user);
    assert_eq!(second.account, first.account);
    assert_eq!(first.account.email, address);
    assert_eq!(first.account.role, Role::Trader);
    assert_eq!(first.account.consent_version, consent);
    assert!(first.account.consent_current);
    assert_eq!(first.account.created_at, at(0));
    assert_ne!(second.session, first.session);
    assert_eq!(identity.count("SELECT count(*) FROM barras.users").await, 1);
    assert_eq!(
        identity.count("SELECT count(*) FROM barras.sessions").await,
        2
    );
    assert_eq!(
        identity
            .count(
                "SELECT count(*) FROM barras.user_identities \
                 WHERE provider = 'email' AND subject = 'ana@example.com'"
            )
            .await,
        1
    );
    assert_eq!(
        identity
            .count("SELECT count(*) FROM barras.user_consents")
            .await,
        1
    );
}

#[tokio::test]
async fn a_sign_in_with_a_consent_never_published_leaves_nothing() {
    let identity = Identity::start().await;

    let error = identity
        .accounts
        .sign_up_or_in(
            &email("ana@example.com"),
            &version("draft-9"),
            unnamed(token(1)),
            at(0),
        )
        .await
        .unwrap_err();

    assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
    assert_eq!(identity.count("SELECT count(*) FROM barras.users").await, 0);
    assert_eq!(
        identity.count("SELECT count(*) FROM barras.sessions").await,
        0
    );
}

#[tokio::test]
async fn two_first_sign_ins_at_once_make_one_account_and_two_sessions() {
    let identity = Identity::start().await;
    let address = email("ana@example.com");
    let consent = version("draft-1");

    let (first, second) = tokio::join!(
        identity
            .accounts
            .sign_up_or_in(&address, &consent, unnamed(token(1)), at(0)),
        identity
            .accounts
            .sign_up_or_in(&address, &consent, unnamed(token(2)), at(0)),
    );
    let (first, second) = (first.unwrap(), second.unwrap());

    assert_eq!(first.account.id, second.account.id);
    assert!(first.new_user ^ second.new_user);
    assert_eq!(identity.count("SELECT count(*) FROM barras.users").await, 1);
    assert_eq!(
        identity.count("SELECT count(*) FROM barras.sessions").await,
        2
    );
}

#[tokio::test]
async fn a_subject_s_first_sign_in_creates_the_account_and_a_later_one_signs_it_in() {
    let identity = Identity::start().await;

    let first = identity
        .sign_in_with(&apple("001.a", Some("ana@example.com")), token(1), at(0))
        .await
        .unwrap();
    // Apple names the address in its first token alone.
    let second = identity
        .sign_in_with(&apple("001.a", None), token(2), at(60))
        .await
        .unwrap();

    assert!(first.new_user);
    assert!(!second.new_user);
    assert_eq!(second.account, first.account);
    assert_eq!(first.account.email, email("ana@example.com"));
    assert_eq!(first.account.role, Role::Trader);
    assert!(first.account.consent_current);
    assert_eq!(first.account.created_at, at(0));
    assert_ne!(second.session, first.session);
    // The provider's identity alone: no code was sent to the address.
    assert_eq!(identity.rows().await, [1, 1, 1, 2]);
    assert_eq!(
        identity.identities_of("001.a").await,
        [held_by("apple", first.account.id, "ana@example.com")]
    );
}

#[tokio::test]
async fn a_user_of_an_email_code_gains_an_apple_identity_and_stays_one_user() {
    let identity = Identity::start().await;
    let (user, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;

    let linked = identity
        .sign_in_with(&apple("001.a", Some("ana@example.com")), token(2), at(60))
        .await
        .unwrap();
    let by_subject = identity
        .sign_in_with(&apple("001.a", None), token(3), at(120))
        .await
        .unwrap();

    assert!(!linked.new_user);
    assert_eq!(linked.account.id, user);
    assert_eq!(by_subject.account.id, user);
    assert_eq!(identity.rows().await, [1, 2, 1, 3]);
    assert_eq!(
        identity.identities_of("001.a").await,
        [held_by("apple", user, "ana@example.com")]
    );
}

#[tokio::test]
async fn two_first_sign_ins_of_one_subject_at_once_make_one_user() {
    let identity = Identity::start().await;
    let ana = apple("001.a", Some("ana@example.com"));

    let (first, second) = tokio::join!(
        identity.sign_in_with(&ana, token(1), at(0)),
        identity.sign_in_with(&ana, token(2), at(0)),
    );
    let (first, second) = (first.unwrap(), second.unwrap());

    assert_eq!(first.account.id, second.account.id);
    assert!(first.new_user ^ second.new_user);
    assert_eq!(identity.rows().await, [1, 1, 1, 2]);
}

#[tokio::test]
async fn first_sign_ins_of_apple_and_google_at_once_with_one_address_make_one_user() {
    let identity = Identity::start().await;
    let (ana_by_apple, ana_by_google) = (
        apple("001.a", Some("ana@gmail.com")),
        google("1234567890", Some("ana@gmail.com")),
    );

    let (by_apple, by_google) = tokio::join!(
        identity.sign_in_with(&ana_by_apple, token(1), at(0)),
        identity.sign_in_with(&ana_by_google, token(2), at(0)),
    );
    let (by_apple, by_google) = (by_apple.unwrap(), by_google.unwrap());

    assert_eq!(by_apple.account.id, by_google.account.id);
    assert!(by_apple.new_user ^ by_google.new_user);
    assert_eq!(identity.rows().await, [1, 2, 1, 2]);
}

#[tokio::test]
async fn an_unknown_subject_without_a_linkable_address_is_refused_and_writes_nothing() {
    let identity = Identity::start().await;
    let refused = [
        // Google is not authoritative for an address outside gmail.com and a Workspace.
        google("1234567890", Some("ana@example.com")),
        ProviderIdentity {
            email_verified: false,
            ..apple("001.a", Some("ana@example.com"))
        },
        apple("001.a", None),
    ];

    for person in &refused {
        let error = identity
            .sign_in_with(person, token(1), at(0))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "EMAIL_NOT_VERIFIED");
    }
    assert_eq!(identity.rows().await, [0, 0, 0, 0]);

    // A user who holds the address changes nothing: the provider does not vouch for it.
    identity.sign_in("ana@example.com", token(2), at(60)).await;
    for person in &refused {
        let error = identity
            .sign_in_with(person, token(3), at(120))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "EMAIL_NOT_VERIFIED");
    }
    assert_eq!(identity.rows().await, [1, 1, 1, 1]);
}

#[tokio::test]
async fn an_apple_relay_address_makes_a_user_of_its_own() {
    let identity = Identity::start().await;
    let (user, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let relay = "x7k2abcd@privaterelay.appleid.com";

    let relayed = identity
        .sign_in_with(&apple("001.a", Some(relay)), token(2), at(60))
        .await
        .unwrap();

    assert!(relayed.new_user);
    assert_ne!(relayed.account.id, user);
    assert_eq!(relayed.account.email, email(relay));
    assert_eq!(identity.count("SELECT count(*) FROM barras.users").await, 2);
}

#[tokio::test]
async fn an_identity_keeps_its_provider_s_name_and_one_subject_of_two_providers_is_two_users() {
    let identity = Identity::start().await;
    let subject = "000111";

    let by_apple = identity
        .sign_in_with(&apple(subject, Some("ana@example.com")), token(1), at(0))
        .await
        .unwrap();
    let by_google = identity
        .sign_in_with(&google(subject, Some("bea@gmail.com")), token(2), at(0))
        .await
        .unwrap();
    let again_by_apple = identity
        .sign_in_with(&apple(subject, None), token(3), at(60))
        .await
        .unwrap();
    let again_by_google = identity
        .sign_in_with(&google(subject, None), token(4), at(60))
        .await
        .unwrap();

    assert_ne!(by_apple.account.id, by_google.account.id);
    assert_eq!(again_by_apple.account.id, by_apple.account.id);
    assert_eq!(again_by_google.account.id, by_google.account.id);
    assert_eq!(
        identity.identities_of(subject).await,
        [
            held_by(
                Provider::Apple.as_str(),
                by_apple.account.id,
                "ana@example.com"
            ),
            held_by(
                Provider::Google.as_str(),
                by_google.account.id,
                "bea@gmail.com"
            ),
        ]
    );
}

#[tokio::test]
async fn a_first_sign_in_whose_subject_another_links_first_leaves_no_user_of_its_own() {
    let identity = Identity::start().await;
    let (user, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let mut other = identity.connect().await;
    let mut linking = other.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO barras.user_identities (provider, subject, user_id, email, created_at) \
         VALUES ('apple', '001.a', $1, 'ana@example.com', now())",
    )
    .bind(user.as_uuid())
    .execute(&mut *linking)
    .await
    .unwrap();

    let bea = apple("001.a", Some("bea@example.com"));

    // The sign-in cannot see the link yet, so it creates a user of the address it was given,
    // and waits on the identity's row until the link commits.
    let (signed, ()) = tokio::join!(identity.sign_in_with(&bea, token(2), at(60)), async {
        identity.wait_for_a_lock().await;
        linking.commit().await.unwrap();
    },);
    let signed = signed.unwrap();

    assert_eq!(signed.account.id, user);
    assert!(!signed.new_user);
    assert_eq!(identity.count("SELECT count(*) FROM barras.users").await, 1);
}

#[tokio::test]
async fn a_first_sign_in_whose_address_another_takes_first_links_that_user() {
    let identity = Identity::start().await;
    let held = UserId::generate();
    let mut other = identity.connect().await;
    let mut signing_up = other.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO barras.users (id, email, role, created_at) \
         VALUES ($1, 'ana@example.com', 'trader', now())",
    )
    .bind(held.as_uuid())
    .execute(&mut *signing_up)
    .await
    .unwrap();

    let ana = apple("001.a", Some("ana@example.com"));

    // The sign-in cannot see the user yet, so it tries to make one of the address, and waits on
    // the address's row until the other sign-up commits.
    let (signed, ()) = tokio::join!(identity.sign_in_with(&ana, token(1), at(0)), async {
        identity.wait_for_a_lock().await;
        signing_up.commit().await.unwrap();
    },);
    let signed = signed.unwrap();

    assert_eq!(signed.account.id, held);
    assert!(!signed.new_user);
    assert_eq!(identity.rows().await, [1, 1, 1, 1]);
    assert_eq!(
        identity.identities_of("001.a").await,
        [held_by("apple", held, "ana@example.com")]
    );
}

#[tokio::test]
async fn an_account_tells_whether_it_accepted_the_consent_published_last() {
    let identity = Identity::start().await;
    let (user, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;

    identity.publish_draft_2().await;
    let outdated = identity.accounts.me(user).await.unwrap();
    let accepted = identity
        .accounts
        .accept(user, &version("draft-2"), at(60))
        .await
        .unwrap();
    let again = identity
        .accounts
        .accept(user, &version("draft-2"), at(120))
        .await
        .unwrap();

    assert_eq!(outdated.consent_version, version("draft-1"));
    assert!(!outdated.consent_current);
    assert_eq!(accepted.consent_version, version("draft-2"));
    assert!(accepted.consent_current);
    assert_eq!(again, accepted);
    let first_acceptance: OffsetDateTime = sqlx::query_scalar(
        "SELECT accepted_at FROM barras.user_consents uc \
         JOIN barras.consent_versions cv ON cv.id = uc.consent_version_id \
         WHERE cv.name = 'draft-2'",
    )
    .fetch_one(&mut identity.connect().await)
    .await
    .unwrap();
    assert_eq!(first_acceptance, at(60));
}

#[tokio::test]
async fn the_consents_list_each_version_accepted_with_its_own_text_the_newest_first() {
    let identity = Identity::start().await;
    let (ana, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let first = identity.text_of("draft-1").await;
    let first = |current| ("draft-1".to_owned(), first.clone(), 0, current);
    let second = ("draft-2".to_owned(), "draft two".to_owned(), 60, true);

    assert_eq!(identity.consents_of(ana).await, [first(true)]);

    identity.publish_draft_2().await;
    assert_eq!(identity.consents_of(ana).await, [first(false)]);

    let draft_2 = version("draft-2");
    for seconds in [60, 120] {
        let accept = identity.accounts.accept(ana, &draft_2, at(seconds));
        accept.await.unwrap();
    }
    assert_eq!(identity.consents_of(ana).await, [second, first(false)]);
}

#[tokio::test]
async fn two_consents_accepted_at_once_go_by_version() {
    let identity = Identity::start().await;
    identity.publish_draft_2().await;
    let ana = identity
        .accounts
        .sign_up_or_in(
            &email("ana@example.com"),
            &version("draft-2"),
            unnamed(token(1)),
            at(0),
        )
        .await
        .unwrap()
        .account
        .id;
    identity
        .accounts
        .accept(ana, &version("draft-1"), at(0))
        .await
        .unwrap();

    let listed = identity.accounts.consents(ana).await.unwrap();

    assert_eq!(
        listed
            .iter()
            .map(|consent| (consent.version.as_str(), consent.current))
            .collect::<Vec<_>>(),
        [("draft-1", false), ("draft-2", true)]
    );
}

#[tokio::test]
async fn the_consents_of_another_person_are_never_listed_and_a_missing_one_has_none() {
    let identity = Identity::start().await;
    let (ana, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (eva, _) = identity.sign_in("eva@example.com", token(2), at(60)).await;
    let text = identity.text_of("draft-1").await;

    let of = |second| ("draft-1".to_owned(), text.clone(), second, true);
    assert_eq!(identity.consents_of(ana).await, [of(0)]);
    assert_eq!(identity.consents_of(eva).await, [of(60)]);
    let missing = identity.accounts.consents(UserId::generate()).await;
    assert_eq!(missing.unwrap(), []);
}

#[tokio::test]
async fn the_consents_list_reads_the_primary() {
    let identity = Identity::start().await;
    let (ana, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let accounts = AccountRepository::new(&identity.pools_without_a_replica());

    let listed = accounts.consents(ana).await.unwrap();

    assert_eq!(listed.len(), 1);
}

#[tokio::test]
async fn the_account_of_a_person_who_is_gone_answers_that_their_session_ended() {
    let identity = Identity::start().await;
    let (user, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    identity.delete_person(user).await;

    let gone = identity.accounts.me(user).await.unwrap_err();
    let never_was = identity.accounts.me(UserId::generate()).await.unwrap_err();
    let accepted = identity
        .accounts
        .accept(user, &version("draft-1"), at(60))
        .await
        .unwrap_err();

    assert_eq!(gone.code(), "SESSION_ENDED");
    assert_eq!(never_was.code(), "SESSION_ENDED");
    assert_eq!(
        accepted.code(),
        "IDENTITY_UNAVAILABLE",
        "only the account says so"
    );
}

#[tokio::test]
async fn an_account_without_a_consent_or_a_consent_never_published_is_an_outage() {
    let identity = Identity::start().await;
    let (user, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;

    let unpublished = identity
        .accounts
        .accept(user, &version("draft-9"), at(60))
        .await
        .unwrap_err();
    sqlx::query("DELETE FROM barras.user_consents WHERE user_id = $1")
        .bind(user.as_uuid())
        .execute(&mut identity.connect().await)
        .await
        .unwrap();
    let damaged = identity.accounts.me(user).await.unwrap_err();

    assert_eq!(unpublished.code(), "IDENTITY_UNAVAILABLE");
    assert_eq!(damaged.code(), "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn the_name_and_the_phone_number_set_are_what_the_account_answers() {
    let identity = Identity::start().await;
    let (user, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let fresh = identity.accounts.me(user).await.unwrap();
    assert_eq!((fresh.name, fresh.phone), (None, None));

    let name = PersonName::parse("Ana María").unwrap();
    let phone = PhoneNumber::parse("+573001234567").unwrap();
    identity
        .accounts
        .set_details(user, &name, Some(&phone))
        .await
        .unwrap();
    let set = identity.accounts.me(user).await.unwrap();
    assert_eq!((set.name, set.phone), (Some(name.clone()), Some(phone)));

    identity
        .accounts
        .set_details(user, &name, None)
        .await
        .unwrap();
    let cleared = identity.accounts.me(user).await.unwrap();
    assert_eq!((cleared.name, cleared.phone), (Some(name), None));
}

#[tokio::test]
async fn the_details_of_a_user_the_table_lacks_are_an_outage() {
    let identity = Identity::start().await;

    let missing = identity
        .accounts
        .set_details(UserId::generate(), &PersonName::parse("Ana").unwrap(), None)
        .await
        .unwrap_err();

    assert_eq!(missing.code(), "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn the_table_refuses_a_name_or_a_phone_number_its_type_would_refuse() {
    let identity = Identity::start().await;
    let (user, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let too_long = "a".repeat(51);

    for (statement, value, constraint) in [
        (
            "UPDATE barras.users SET name = $1 WHERE id = $2",
            too_long.as_str(),
            "users_name_check",
        ),
        (
            "UPDATE barras.users SET name = $1 WHERE id = $2",
            "Ana\nMaría",
            "users_name_check",
        ),
        (
            "UPDATE barras.users SET name = $1 WHERE id = $2",
            "   ",
            "users_name_check",
        ),
        (
            "UPDATE barras.users SET name = $1 WHERE id = $2",
            " Ana",
            "users_name_check",
        ),
        (
            "UPDATE barras.users SET name = $1 WHERE id = $2",
            "Ana\u{3000}",
            "users_name_check",
        ),
        (
            "UPDATE barras.users SET name = $1 WHERE id = $2",
            "Ana\u{2028}María",
            "users_name_check",
        ),
        (
            "UPDATE barras.users SET name = $1 WHERE id = $2",
            "Ana\u{202E}María",
            "users_name_check",
        ),
        (
            "UPDATE barras.users SET name = $1 WHERE id = $2",
            "Ana\u{2066}María",
            "users_name_check",
        ),
        (
            "UPDATE barras.users SET phone = $1 WHERE id = $2",
            "573001234567",
            "users_phone_check",
        ),
    ] {
        let refused = sqlx::query(statement)
            .bind(value)
            .bind(user.as_uuid())
            .execute(&mut identity.connect().await)
            .await
            .unwrap_err();

        let refusal = refused.as_database_error().unwrap();
        assert_eq!(refusal.code().as_deref(), Some("23514"), "{value:?}");
        assert_eq!(refusal.constraint(), Some(constraint), "{value:?}");
    }
}

#[tokio::test]
async fn the_table_takes_every_name_its_type_keeps() {
    let identity = Identity::start().await;
    let (user, _) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let fifty = "ñ".repeat(50);

    for value in [
        "A",
        "Ana María",
        "José-Luis O'Brien",
        "李小龙",
        "Ana 👩\u{200D}💻",
        fifty.as_str(),
    ] {
        sqlx::query("UPDATE barras.users SET name = $1 WHERE id = $2")
            .bind(value)
            .bind(user.as_uuid())
            .execute(&mut identity.connect().await)
            .await
            .unwrap();
    }
}

/// Each table that keeps a device's name: what writes one to the row of a user, and the CHECK that
/// refuses it.
const DEVICE_NAMES: [(&str, &str); 2] = [
    (
        "UPDATE barras.sessions SET device_name = $1 WHERE user_id = $2",
        "sessions_device_name_check",
    ),
    (
        "UPDATE barras.passkeys SET device_name = $1 WHERE user_id = $2",
        "passkeys_device_name_check",
    ),
];

/// Whether the type keeps `text` as it is, neither refused nor trimmed.
fn is_a_device_name(text: &str) -> bool {
    DeviceName::parse(text).is_ok_and(|name| name.as_str() == text)
}

#[tokio::test]
async fn the_tables_refuse_a_device_name_its_type_would_refuse() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.register(ana, &passkey(1), at(0)).await;
    let too_long = "a".repeat(65);

    for (statement, constraint) in DEVICE_NAMES {
        for value in [
            "",
            too_long.as_str(),
            "Pixel\n9",
            "Pixel\u{85}9",
            "   ",
            " Pixel 9",
            "Pixel 9\u{3000}",
            "Pixel\u{2028}9",
            "Pixel\u{202E}9",
            "Pixel\u{2066}9",
        ] {
            assert!(!is_a_device_name(value), "{value:?}");
            let refused = sqlx::query(statement)
                .bind(value)
                .bind(ana.user.as_uuid())
                .execute(&mut identity.connect().await)
                .await
                .unwrap_err();

            let refusal = refused.as_database_error().unwrap();
            assert_eq!(refusal.code().as_deref(), Some("23514"), "{value:?}");
            assert_eq!(refusal.constraint(), Some(constraint), "{value:?}");
        }
    }
}

#[tokio::test]
async fn the_tables_take_every_device_name_its_type_keeps() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.register(ana, &passkey(1), at(0)).await;
    let longest = "ñ".repeat(64);

    for (statement, _) in DEVICE_NAMES {
        for value in [
            "X",
            "iPhone 17 Pro",
            "Samsung SM-S938B/DS",
            "小米 15",
            "Ana 👩\u{200D}💻",
            longest.as_str(),
        ] {
            assert!(is_a_device_name(value), "{value:?}");
            let written = sqlx::query(statement)
                .bind(value)
                .bind(ana.user.as_uuid())
                .execute(&mut identity.connect().await)
                .await
                .unwrap();

            assert_eq!(written.rows_affected(), 1, "{value:?}");
        }
    }
}

#[tokio::test]
async fn each_sign_in_stores_its_device_s_name_and_no_refresh_changes_it() {
    let identity = Identity::start().await;
    let asking = identity.asker("ana@gmail.com", token(1)).await;
    let held = identity.register(asking, &passkey(1), at(0)).await;

    for (first, name) in [(10, Some("Ana's phone")), (20, None)] {
        let session = |n| NewSession {
            token: token(first + n),
            device_name: name.map(|name| DeviceName::parse(name).unwrap()),
        };
        let person = google("g-1", Some("ana@gmail.com"));
        let draft = version("draft-1");
        let signed = [
            identity
                .accounts
                .sign_up_or_in(&email("ana@gmail.com"), &draft, session(0), at(0))
                .await,
            identity
                .accounts
                .sign_in_with_provider(&person, &draft, session(1), at(0))
                .await,
            identity
                .passkeys
                .sign_in(&held, None, session(2), at(0))
                .await,
        ];

        for (presented, signed) in (first..).zip(signed) {
            let started = signed.unwrap().session.as_uuid();
            assert_eq!(identity.device_name(started).await.as_deref(), name);

            let refreshed = identity
                .sessions
                .rotate(token(presented), token(presented + 3), at(60), LIFETIMES)
                .await;

            assert_eq!(rotated(refreshed).session.as_uuid(), started);
            assert_eq!(identity.device_name(started).await.as_deref(), name);
        }
    }
}

#[tokio::test]
async fn a_live_token_rotates_and_its_successor_rotates_in_turn() {
    let identity = Identity::start().await;
    let (user, session) = identity.sign_in("ana@example.com", token(1), at(0)).await;

    let first = identity
        .sessions
        .rotate(token(1), token(2), at(60), LIFETIMES)
        .await;
    let second = identity
        .sessions
        .rotate(token(2), token(3), at(120), LIFETIMES)
        .await;

    let (first, second) = (rotated(first), rotated(second));
    assert_eq!(first.session.as_uuid(), session);
    assert_eq!(first.account.id, user);
    assert_eq!(second.session.as_uuid(), session);
    // Each rotation carries the session's start, its sign-in, never its own time.
    assert_eq!(first.created_at, at(0));
    assert_eq!(second.created_at, at(0));
    assert_eq!(
        identity.token_row(token(1)).await,
        (Some(at(60)), Some(token(2).as_bytes().to_vec()))
    );
    assert_eq!(
        identity.token_row(token(2)).await,
        (Some(at(120)), Some(token(3).as_bytes().to_vec()))
    );
    assert_eq!(
        identity.live_tokens(session).await,
        [token(3).as_bytes().to_vec()]
    );
    assert_eq!(identity.last_used(session).await, at(120));
}

#[tokio::test]
async fn a_token_replaced_within_the_grace_rotates_once_more_and_then_revokes_its_session() {
    let identity = Identity::start().await;
    let (_, session) = identity.sign_in("ana@example.com", token(1), at(0)).await;

    let first = identity
        .sessions
        .rotate(token(1), token(2), at(60), LIFETIMES)
        .await;
    let again = identity
        .sessions
        .rotate(token(1), token(3), at(70), LIFETIMES)
        .await;
    let third = identity
        .sessions
        .rotate(token(1), token(4), at(80), LIFETIMES)
        .await;

    rotated(first);
    rotated(again);
    assert_eq!(third.unwrap(), reused(session));
    // The successor the grace retired: replaced, by no token. The presented one keeps its own.
    assert_eq!(identity.token_row(token(2)).await, (Some(at(70)), None));
    assert_eq!(
        identity.token_row(token(1)).await,
        (Some(at(60)), Some(token(2).as_bytes().to_vec()))
    );
    assert_eq!(
        identity.revocation(session).await,
        (Some(at(80)), Some("reuse".to_owned()))
    );
    let after = identity
        .sessions
        .rotate(token(3), token(5), at(90), LIFETIMES)
        .await;
    assert_eq!(after.unwrap(), Refreshed::Refused);
}

#[tokio::test]
async fn a_token_presented_after_the_grace_revokes_its_session_and_ends_its_successor() {
    let identity = Identity::start().await;
    let (_, session) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let first = identity
        .sessions
        .rotate(token(1), token(2), at(60), LIFETIMES)
        .await;
    rotated(first);

    let late = identity
        .sessions
        .rotate(token(1), token(3), at(91), LIFETIMES)
        .await;
    let successor = identity
        .sessions
        .rotate(token(2), token(4), at(92), LIFETIMES)
        .await;
    let late_again = identity
        .sessions
        .rotate(token(1), token(5), at(93), LIFETIMES)
        .await;

    assert_eq!(late.unwrap(), reused(session));
    assert_eq!(successor.unwrap(), Refreshed::Refused);
    // Its session has ended already: only the presentation that ended it is a reuse.
    assert_eq!(late_again.unwrap(), Refreshed::Refused);
    assert_eq!(
        identity.revocation(session).await,
        (Some(at(91)), Some("reuse".to_owned()))
    );
    assert_eq!(
        identity.live_tokens(session).await,
        [token(2).as_bytes().to_vec()]
    );
}

#[tokio::test]
async fn a_session_past_a_lifetime_is_refused_and_nothing_is_written() {
    let identity = Identity::start().await;
    let (_, idle) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (_, old) = identity.sign_in("ana@example.com", token(2), at(0)).await;
    let short = SessionLifetimes {
        idle: Duration::days(1),
        absolute: Duration::hours(1),
    };

    let after_idle = identity
        .sessions
        .rotate(token(1), token(3), at(0) + Duration::days(31), LIFETIMES)
        .await;
    let after_absolute = identity
        .sessions
        .rotate(token(2), token(4), at(0) + Duration::hours(2), short)
        .await;

    assert_eq!(after_idle.unwrap(), Refreshed::Refused);
    assert_eq!(after_absolute.unwrap(), Refreshed::Refused);
    for (session, first) in [(idle, token(1)), (old, token(2))] {
        assert_eq!(identity.revocation(session).await, (None, None));
        assert_eq!(identity.last_used(session).await, at(0));
        assert_eq!(
            identity.live_tokens(session).await,
            [first.as_bytes().to_vec()]
        );
    }
    assert_eq!(
        identity
            .count("SELECT count(*) FROM barras.refresh_tokens")
            .await,
        2
    );
}

#[tokio::test]
async fn an_unknown_token_rotates_nothing() {
    let identity = Identity::start().await;
    identity.sign_in("ana@example.com", token(1), at(0)).await;

    let unknown = identity
        .sessions
        .rotate(token(9), token(2), at(60), LIFETIMES)
        .await;

    assert_eq!(unknown.unwrap(), Refreshed::Refused);
    assert_eq!(
        identity
            .count("SELECT count(*) FROM barras.refresh_tokens")
            .await,
        1
    );
}

#[tokio::test]
async fn one_token_rotated_twice_at_once_leaves_one_live_token() {
    let identity = Identity::start().await;
    let (_, session) = identity.sign_in("ana@example.com", token(1), at(0)).await;

    let (first, second) = tokio::join!(
        identity
            .sessions
            .rotate(token(1), token(2), at(60), LIFETIMES),
        identity
            .sessions
            .rotate(token(1), token(3), at(60), LIFETIMES),
    );

    rotated(first);
    rotated(second);
    let live = identity.live_tokens(session).await;
    assert_eq!(live.len(), 1);
    let retired = if live[0] == token(2).as_bytes().to_vec() {
        token(3)
    } else {
        token(2)
    };
    assert_eq!(identity.token_row(retired).await, (Some(at(60)), None));
    assert_eq!(identity.revocation(session).await, (None, None));
}

#[tokio::test]
async fn a_token_and_its_live_successor_rotated_at_once_revoke_their_session() {
    let identity = Identity::start().await;
    let (_, session) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let first = identity
        .sessions
        .rotate(token(1), token(2), at(60), LIFETIMES)
        .await;
    rotated(first);

    let (old, successor) = tokio::join!(
        identity
            .sessions
            .rotate(token(1), token(3), at(70), LIFETIMES),
        identity
            .sessions
            .rotate(token(2), token(4), at(70), LIFETIMES),
    );

    // The one that runs second finds its token replaced by a rotation it did not see.
    let (old, successor) = (old.unwrap(), successor.unwrap());
    let last = if matches!(old, Refreshed::Rotated(_)) {
        successor
    } else {
        rotated(Ok(successor));
        old
    };
    assert_eq!(last, reused(session));
    assert_eq!(
        identity.revocation(session).await,
        (Some(at(70)), Some("reuse".to_owned()))
    );
}

#[tokio::test]
async fn of_two_presentations_of_a_replaced_token_at_once_one_is_the_reuse() {
    let identity = Identity::start().await;
    let (_, session) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let first = identity
        .sessions
        .rotate(token(1), token(2), at(60), LIFETIMES)
        .await;
    rotated(first);
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    sqlx::query("SELECT id FROM barras.sessions WHERE id = $1 FOR UPDATE")
        .bind(session)
        .execute(&mut *held)
        .await
        .unwrap();

    // Both are past their start before either goes on, so that the second has to see that the
    // first ended the session while it waited.
    let both = async {
        tokio::join!(
            identity
                .sessions
                .rotate(token(1), token(3), at(100), LIFETIMES),
            identity
                .sessions
                .rotate(token(1), token(4), at(100), LIFETIMES),
            async {
                identity.wait_for_locks(2).await;
                held.rollback().await.unwrap();
            }
        )
    };
    let (one, other, ()) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("neither waits without end");

    let answers = [one.unwrap(), other.unwrap()];
    assert!(answers.contains(&reused(session)), "{answers:?}");
    assert!(answers.contains(&Refreshed::Refused), "{answers:?}");
    assert_eq!(
        identity.revocation(session).await,
        (Some(at(100)), Some("reuse".to_owned()))
    );
}

#[tokio::test]
async fn ending_a_session_signs_it_out_once() {
    let identity = Identity::start().await;
    let (_, signed_out) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (_, reused) = identity.sign_in("ana@example.com", token(2), at(0)).await;
    identity
        .sessions
        .rotate(token(2), token(3), at(10), LIFETIMES)
        .await
        .unwrap();
    identity
        .sessions
        .rotate(token(2), token(4), at(100), LIFETIMES)
        .await
        .unwrap();

    identity.sessions.end(token(1), at(60)).await.unwrap();
    identity.sessions.end(token(1), at(120)).await.unwrap();
    identity.sessions.end(token(3), at(120)).await.unwrap();
    identity.sessions.end(token(9), at(120)).await.unwrap();

    assert_eq!(
        identity.revocation(signed_out).await,
        (Some(at(60)), Some("sign_out".to_owned()))
    );
    assert_eq!(
        identity.revocation(reused).await,
        (Some(at(100)), Some("reuse".to_owned()))
    );
    let after = identity
        .sessions
        .rotate(token(1), token(5), at(130), LIFETIMES)
        .await;
    assert_eq!(after.unwrap(), Refreshed::Refused);
}

/// What the CHECKs of `barras.sessions` say of a revocation at `revoked_at` for `reason`: the
/// constraint that refuses it, if one does.
async fn refusal(
    identity: &Identity,
    session: Uuid,
    revoked_at: Option<OffsetDateTime>,
    reason: Option<&str>,
) -> Option<String> {
    let written = sqlx::query(
        "UPDATE barras.sessions SET revoked_at = $2, revoked_reason = $3 WHERE id = $1",
    )
    .bind(session)
    .bind(revoked_at)
    .bind(reason)
    .execute(&mut identity.connect().await)
    .await;
    let refused = written.err()?;
    let refusal = refused.as_database_error().unwrap();
    assert_eq!(refusal.code().as_deref(), Some("23514"), "{reason:?}");
    refusal.constraint().map(str::to_owned)
}

#[tokio::test]
async fn the_table_takes_four_reasons_for_a_revocation_and_no_other() {
    let identity = Identity::start().await;
    let (_, session) = identity.sign_in("ana@example.com", token(1), at(0)).await;

    for reason in ["sign_out", "reuse", "closed", "account_deletion"] {
        let refused = refusal(&identity, session, Some(at(1)), Some(reason)).await;
        assert_eq!(refused, None, "{reason}");
    }

    let unknown = refusal(&identity, session, Some(at(1)), Some("expired")).await;
    assert_eq!(unknown.as_deref(), Some("sessions_revoked_reason_check"));
    for (revoked_at, reason) in [(None, Some("closed")), (Some(at(1)), None)] {
        let half = refusal(&identity, session, revoked_at, reason).await;
        assert_eq!(half.as_deref(), Some("sessions_check"), "{reason:?}");
    }
}

#[tokio::test]
async fn the_list_shows_the_live_sessions_of_their_person_the_last_used_first() {
    let identity = Identity::start().await;
    let (ana, first) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (_, second) = identity.sign_in("ana@example.com", token(2), at(50)).await;
    let (_, signed_out) = identity.sign_in("ana@example.com", token(3), at(55)).await;
    identity.sign_in("bob@example.com", token(4), at(60)).await;
    let named = NewSession {
        token: token(5),
        device_name: Some(DeviceName::parse("iPhone 17 Pro").unwrap()),
    };
    let last = identity
        .accounts
        .sign_up_or_in(
            &email("ana@example.com"),
            &version("draft-1"),
            named,
            at(60),
        )
        .await
        .unwrap()
        .session;
    identity.sessions.end(token(3), at(60)).await.unwrap();
    // Used as late as the second, and written after it: only its id puts it first.
    let refreshed = identity
        .sessions
        .rotate(token(1), token(6), at(50), LIFETIMES)
        .await;
    rotated(refreshed);

    let live = identity.sessions.live(ana, at(70), LIFETIMES).await;

    assert!(first < second);
    let unnamed_session = |id, created_at| LiveSession {
        id: SessionId::from_uuid(id),
        device_name: None,
        created_at,
        last_used_at: at(50),
    };
    assert_eq!(
        live.unwrap(),
        [
            LiveSession {
                id: last,
                device_name: Some(DeviceName::parse("iPhone 17 Pro").unwrap()),
                created_at: at(60),
                last_used_at: at(60),
            },
            unnamed_session(first, at(0)),
            unnamed_session(second, at(50)),
        ],
        "neither the session signed out, {signed_out}, nor another person's"
    );
    let nobody = identity
        .sessions
        .live(UserId::generate(), at(70), LIFETIMES)
        .await;
    assert!(nobody.unwrap().is_empty());
}

#[tokio::test]
async fn the_list_reads_the_primary() {
    let identity = Identity::start().await;
    let (ana, session) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let sessions = SessionRepository::new(&identity.pools_without_a_replica());

    let live = sessions.live(ana, at(1), LIFETIMES).await.unwrap();

    assert_eq!(ids(&live), [session]);
}

#[tokio::test]
async fn the_sessions_past_the_list_are_closed_with_the_others() {
    let identity = Identity::start().await;
    let mut started = Vec::new();
    for n in 1..=51 {
        started.push(
            identity
                .sign_in("ana@example.com", token(n), at(i64::from(n)))
                .await,
        );
    }
    started.reverse();
    let (ana, asking) = started[0];

    let live = identity.sessions.live(ana, at(60), LIFETIMES).await;
    let closed = identity
        .sessions
        .close_others(asker(ana, asking), at(60), LIFETIMES)
        .await;

    let last_used: Vec<Uuid> = started[..LISTED_SESSIONS]
        .iter()
        .map(|(_, id)| *id)
        .collect();
    assert_eq!(ids(&live.unwrap()), last_used);
    assert_eq!(closed.unwrap(), 50);
    let left = identity.sessions.live(ana, at(60), LIFETIMES).await;
    assert_eq!(ids(&left.unwrap()), [asking]);
}

/// Sessions of `user` at each side of the idle and the absolute end, as judged at `now`, a
/// microsecond apart, the table's finest step: each with whether `Session::ended` calls it live.
async fn at_each_end(identity: &Identity, user: UserId, now: OffsetDateTime) -> Vec<(Uuid, bool)> {
    // Cut to the microsecond, so that the rule judges the very instants the table keeps.
    let start = now.replace_microsecond(now.microsecond()).unwrap();
    let mut sessions = Vec::new();
    for step in [-1, 0, 1].map(Duration::microseconds) {
        for (created_at, last_used_at) in [
            (start - Duration::days(60), start - LIFETIMES.idle + step),
            (
                start - LIFETIMES.absolute + step,
                start - Duration::minutes(1),
            ),
        ] {
            let session = Session {
                id: SessionId::generate(),
                user,
                created_at,
                last_used_at,
                revoked: false,
            };
            sqlx::query(
                "INSERT INTO barras.sessions (id, user_id, created_at, last_used_at) \
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(session.id.as_uuid())
            .bind(user.as_uuid())
            .bind(created_at)
            .bind(last_used_at)
            .execute(&mut identity.connect().await)
            .await
            .unwrap();
            sessions.push((
                session.id.as_uuid(),
                session.ended(LIFETIMES, now).is_none(),
            ));
        }
    }
    sessions
}

#[tokio::test]
async fn the_list_and_the_closing_of_the_others_end_a_session_when_its_rule_does() {
    let identity = Identity::start().await;
    // The second carries nanoseconds that no column keeps.
    for (address, first, now) in [
        ("ana@example.com", token(1), at(0)),
        (
            "bob@example.com",
            token(2),
            at(0) + Duration::nanoseconds(999),
        ),
    ] {
        let (user, asking) = identity.sign_in(address, first, now).await;
        let sessions = at_each_end(&identity, user, now).await;
        let mut live: Vec<Uuid> = sessions
            .iter()
            .filter_map(|(id, live)| live.then_some(*id))
            .collect();
        assert_eq!(live.len(), 2, "one past each end: {sessions:?}");

        let listed = identity.sessions.live(user, now, LIFETIMES).await.unwrap();
        let closed = identity
            .sessions
            .close_others(asker(user, asking), now, LIFETIMES)
            .await;

        let closed_for = |live: &bool| live.then(|| "closed".to_owned());
        for (id, live) in &sessions {
            let (_, reason) = identity.revocation(*id).await;
            assert_eq!(reason, closed_for(live), "{id} of {sessions:?}");
        }
        assert_eq!(closed.unwrap(), 2);
        let mut listed = ids(&listed);
        listed.sort_unstable();
        live.push(asking);
        live.sort_unstable();
        assert_eq!(listed, live);
    }
}

#[tokio::test]
async fn a_live_session_closes_another_of_its_person_once() {
    let identity = Identity::start().await;
    let (ana, asking) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (_, other) = identity.sign_in("ana@example.com", token(2), at(0)).await;
    let ana = asker(ana, asking);
    let other_id = SessionId::from_uuid(other);

    let closed = identity
        .sessions
        .close(ana, other_id, at(60), LIFETIMES)
        .await;
    let again = identity
        .sessions
        .close(ana, other_id, at(70), LIFETIMES)
        .await;

    closed.unwrap();
    assert_eq!(again.unwrap_err().code(), "SESSION_NOT_FOUND");
    let refreshed = identity
        .sessions
        .rotate(token(2), token(3), at(80), LIFETIMES)
        .await;
    assert_eq!(refreshed.unwrap(), Refreshed::Refused);
    assert_eq!(
        identity.revocation(other).await,
        (Some(at(60)), Some("closed".to_owned()))
    );
    assert_eq!(identity.revocation(asking).await, (None, None));
}

#[tokio::test]
async fn a_session_may_close_itself() {
    let identity = Identity::start().await;
    let (ana, asking) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let ana = asker(ana, asking);

    let closed = identity
        .sessions
        .close(ana, ana.session, at(60), LIFETIMES)
        .await;
    let again = identity
        .sessions
        .close(ana, ana.session, at(70), LIFETIMES)
        .await;

    closed.unwrap();
    assert_eq!(again.unwrap_err().code(), "SESSION_ENDED");
    assert_eq!(
        identity.revocation(asking).await,
        (Some(at(60)), Some("closed".to_owned()))
    );
}

/// Sessions that ended each in its own way by `at(0)`: signed out, idle for too long, and started
/// too long ago.
async fn ended_sessions(identity: &Identity, address: &str) -> [Uuid; 3] {
    let (_, signed_out) = identity.sign_in(address, token(101), at(-60)).await;
    identity.sessions.end(token(101), at(-30)).await.unwrap();
    let idle_since = at(0) - LIFETIMES.idle;
    let (_, idle) = identity.sign_in(address, token(102), idle_since).await;
    let started = at(0) - LIFETIMES.absolute;
    let (_, absolute) = identity.sign_in(address, token(103), started).await;
    sqlx::query("UPDATE barras.sessions SET last_used_at = $2 WHERE id = $1")
        .bind(absolute)
        .bind(at(-60))
        .execute(&mut identity.connect().await)
        .await
        .unwrap();
    [signed_out, idle, absolute]
}

#[tokio::test]
async fn only_a_live_session_of_the_asker_can_be_closed() {
    let identity = Identity::start().await;
    let (ana, asking) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (_, of_bob) = identity.sign_in("bob@example.com", token(2), at(0)).await;
    let [signed_out, idle, absolute] = ended_sessions(&identity, "ana@example.com").await;

    for target in [Uuid::now_v7(), of_bob, signed_out, idle, absolute] {
        let refused = identity
            .sessions
            .close(
                asker(ana, asking),
                SessionId::from_uuid(target),
                at(0),
                LIFETIMES,
            )
            .await;
        assert_eq!(refused.unwrap_err().code(), "SESSION_NOT_FOUND");
    }

    assert_eq!(
        identity.revocation(signed_out).await,
        (Some(at(-30)), Some("sign_out".to_owned()))
    );
    for untouched in [asking, of_bob, idle, absolute] {
        assert_eq!(identity.revocation(untouched).await, (None, None));
    }
}

#[tokio::test]
async fn a_session_that_is_not_a_live_one_of_the_asker_closes_nothing_and_learns_nothing() {
    let identity = Identity::start().await;
    let (ana, live) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (bob, of_bob) = identity.sign_in("bob@example.com", token(2), at(0)).await;
    let [signed_out, idle, absolute] = ended_sessions(&identity, "ana@example.com").await;
    let (_, closed) = identity.sign_in("ana@example.com", token(3), at(-60)).await;
    identity
        .sessions
        .close(
            asker(ana, live),
            SessionId::from_uuid(closed),
            at(0),
            LIFETIMES,
        )
        .await
        .unwrap();

    for refused in [
        asker(ana, closed),
        asker(ana, signed_out),
        asker(ana, idle),
        asker(ana, absolute),
        asker(ana, Uuid::now_v7()),
        asker(ana, of_bob),
        asker(bob, live),
        // Nobody: the person is gone, and their token has not expired yet.
        asker(UserId::generate(), live),
    ] {
        // The asker is judged first: the answer is the same whatever the target is.
        for target in [live, of_bob, signed_out, Uuid::now_v7()] {
            let target = SessionId::from_uuid(target);
            let close = identity
                .sessions
                .close(refused, target, at(0), LIFETIMES)
                .await;
            assert_eq!(close.unwrap_err().code(), "SESSION_ENDED", "{refused:?}");
        }
        let others = identity
            .sessions
            .close_others(refused, at(0), LIFETIMES)
            .await;
        assert_eq!(others.unwrap_err().code(), "SESSION_ENDED", "{refused:?}");
    }

    for untouched in [live, of_bob, idle, absolute] {
        assert_eq!(identity.revocation(untouched).await, (None, None));
    }
}

#[tokio::test]
async fn a_step_that_names_another_persons_session_never_waits_for_it() {
    let identity = Identity::start().await;
    let (ana, asking) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (_, of_bob) = identity.sign_in("bob@example.com", token(2), at(0)).await;
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    sqlx::query("SELECT id FROM barras.sessions WHERE id = $1 FOR UPDATE")
        .bind(of_bob)
        .execute(&mut *held)
        .await
        .unwrap();

    // Bob's session is held for as long as the steps run: one that locked it would wait, and two
    // people who name each other's session would each hold what the other waits for.
    let steps = async {
        tokio::join!(
            identity.sessions.close(
                asker(ana, asking),
                SessionId::from_uuid(of_bob),
                at(60),
                LIFETIMES,
            ),
            identity
                .sessions
                .close_others(asker(ana, of_bob), at(60), LIFETIMES),
        )
    };
    let (as_target, as_asker) = tokio::time::timeout(std::time::Duration::from_secs(2), steps)
        .await
        .expect("neither waits for a session of somebody else");
    held.rollback().await.unwrap();

    assert_eq!(as_target.unwrap_err().code(), "SESSION_NOT_FOUND");
    assert_eq!(as_asker.unwrap_err().code(), "SESSION_ENDED");
    assert_eq!(identity.revocation(of_bob).await, (None, None));
}

#[tokio::test]
async fn closing_the_others_leaves_the_asking_session_and_everyone_elses() {
    let identity = Identity::start().await;
    let (ana, asking) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (_, second) = identity.sign_in("ana@example.com", token(2), at(0)).await;
    let (_, third) = identity.sign_in("ana@example.com", token(3), at(0)).await;
    let (_, of_bob) = identity.sign_in("bob@example.com", token(4), at(0)).await;
    let [signed_out, idle, absolute] = ended_sessions(&identity, "ana@example.com").await;
    let ana = asker(ana, asking);

    let closed = identity.sessions.close_others(ana, at(60), LIFETIMES).await;
    let again = identity.sessions.close_others(ana, at(70), LIFETIMES).await;

    assert_eq!(closed.unwrap(), 2);
    assert_eq!(again.unwrap(), 0);
    for closed in [second, third] {
        assert_eq!(
            identity.revocation(closed).await,
            (Some(at(60)), Some("closed".to_owned()))
        );
    }
    let refreshed = identity
        .sessions
        .rotate(token(2), token(5), at(80), LIFETIMES)
        .await;
    assert_eq!(refreshed.unwrap(), Refreshed::Refused);
    assert_eq!(
        identity.revocation(signed_out).await,
        (Some(at(-30)), Some("sign_out".to_owned()))
    );
    for untouched in [asking, of_bob, idle, absolute] {
        assert_eq!(identity.revocation(untouched).await, (None, None));
    }
}

#[tokio::test]
async fn of_two_sessions_that_close_each_other_at_once_one_is_closed() {
    let identity = Identity::start().await;
    let (ana, one) = identity.sign_in("ana@example.com", token(1), at(0)).await;
    let (_, other) = identity.sign_in("ana@example.com", token(2), at(0)).await;
    let (one, other) = (asker(ana, one), asker(ana, other));
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    sqlx::query("SELECT id FROM barras.users WHERE id = $1 FOR UPDATE")
        .bind(ana.as_uuid())
        .execute(&mut *held)
        .await
        .unwrap();

    // Both are past their start before either goes on, so that the second has to see what the
    // first wrote while it waited.
    let both = async {
        tokio::join!(
            identity
                .sessions
                .close(one, other.session, at(60), LIFETIMES),
            identity
                .sessions
                .close(other, one.session, at(60), LIFETIMES),
            async {
                identity.wait_for_locks(2).await;
                held.rollback().await.unwrap();
            }
        )
    };
    let (by_one, by_other, ()) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("neither waits without end");

    let (closed, refused, first) = if by_one.is_ok() {
        (other, by_other, one)
    } else {
        (one, by_one, other)
    };
    assert_eq!(refused.unwrap_err().code(), "SESSION_ENDED");
    assert_eq!(
        identity.revocation(closed.session.as_uuid()).await,
        (Some(at(60)), Some("closed".to_owned()))
    );
    assert_eq!(
        identity.revocation(first.session.as_uuid()).await,
        (None, None)
    );
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage_for_every_step() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let pools = Pools::new(
        "barras-api",
        &DatabaseUrl::parse(&url).unwrap(),
        &DatabaseUrl::parse(&url).unwrap(),
        NonZeroU32::new(4).unwrap(),
    );
    let accounts = AccountRepository::new(&pools);
    let sessions = SessionRepository::new(&pools);
    let consents = ConsentRepository::new(&pools);
    let passkeys = PasskeyRepository::new(&pools);
    let deletions = DeletionRepository::new(&pools);
    let address = email("ana@example.com");
    let consent = version("draft-1");
    let user = UserId::generate();

    let ana = apple("001.a", Some("ana@example.com"));
    let stored = StoredPasskey {
        id: PasskeyId::generate(),
        user,
        record: record(0),
    };
    let new = passkey(1);
    let asking = asker(user, Uuid::now_v7());

    let name = PersonName::parse("Ana").unwrap();

    let (current, signed, by_provider, me, details, accepted, rotated, ended) = tokio::join!(
        consents.current(),
        accounts.sign_up_or_in(&address, &consent, unnamed(token(1)), at(0)),
        accounts.sign_in_with_provider(&ana, &consent, unnamed(token(1)), at(0)),
        accounts.me(user),
        accounts.set_details(user, &name, None),
        accounts.accept(user, &consent, at(0)),
        sessions.rotate(token(1), token(2), at(0), LIFETIMES),
        sessions.end(token(1), at(0)),
    );
    let (context, found, registered, by_passkey) = tokio::join!(
        passkeys.registration_context(user),
        passkeys.find(&new.credential_id),
        passkeys.register(asking, &new, None, at(0), LIFETIMES),
        passkeys.sign_in(&stored, None, unnamed(token(1)), at(0)),
    );

    let (given, live, closed, others, held, removed) = tokio::join!(
        accounts.consents(user),
        sessions.live(user, at(0), LIFETIMES),
        sessions.close(asking, asking.session, at(0), LIFETIMES),
        sessions.close_others(asking, at(0), LIFETIMES),
        passkeys.held(user),
        passkeys.remove(asking, stored.id, at(0), LIFETIMES),
    );
    let unknown = digest(1);
    let (requested, cancelled, retained) = tokio::join!(
        deletions.request(asking, unknown, due(30), at(0), LIFETIMES),
        deletions.cancel(asking, at(0), LIFETIMES),
        deletions.retained(&unknown),
    );

    let codes = [
        current.unwrap_err().code(),
        signed.unwrap_err().code(),
        by_provider.unwrap_err().code(),
        me.unwrap_err().code(),
        details.unwrap_err().code(),
        accepted.unwrap_err().code(),
        rotated.unwrap_err().code(),
        ended.unwrap_err().code(),
        context.unwrap_err().code(),
        found.unwrap_err().code(),
        registered.unwrap_err().code(),
        by_passkey.unwrap_err().code(),
        given.unwrap_err().code(),
        live.unwrap_err().code(),
        closed.unwrap_err().code(),
        others.unwrap_err().code(),
        held.unwrap_err().code(),
        removed.unwrap_err().code(),
        requested.unwrap_err().code(),
        cancelled.unwrap_err().code(),
        retained.unwrap_err().code(),
    ];
    assert_eq!(codes, ["IDENTITY_UNAVAILABLE"; 21]);
}

#[tokio::test]
async fn a_passkey_registered_is_found_by_its_credential_and_signs_in() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;

    let registration = identity.try_register(ana, &passkey(1), at(60)).await;
    let Registration {
        passkey: registered,
        email: address,
    } = registration.unwrap();
    assert_eq!(registered.created_at, at(60));
    assert_eq!(address, email("ana@example.com"));
    let stored = identity.passkeys.find(&credential(1)).await.unwrap();
    let expected = StoredPasskey {
        id: registered.id,
        user: ana.user,
        record: record(0),
    };
    assert_eq!(stored, Some(expected.clone()));
    assert_eq!(identity.passkeys.find(&credential(2)).await.unwrap(), None);
    assert_eq!(identity.passkey_times(registered.id).await, (at(60), None));

    let signed = identity
        .passkeys
        .sign_in(&expected, Some(&record(1)), unnamed(token(2)), at(120))
        .await
        .unwrap();
    assert!(!signed.new_user);
    assert_eq!(
        signed.account,
        identity.accounts.me(ana.user).await.unwrap()
    );
    let replaced = identity.passkeys.find(&credential(1)).await.unwrap();
    assert_eq!(replaced.map(|stored| stored.record), Some(record(1)));
    assert_eq!(
        identity.passkey_times(registered.id).await,
        (at(60), Some(at(120)))
    );
}

#[tokio::test]
async fn a_registration_names_its_user_by_email_and_lists_their_passkeys_alone() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let bea = identity.asker("bea@example.com", token(2)).await;
    let context = |asker: Asker| identity.passkeys.registration_context(asker.user);

    assert_eq!(
        context(ana).await.unwrap(),
        RegistrationContext {
            email: email("ana@example.com"),
            credentials: Vec::new(),
        }
    );

    identity.register(ana, &passkey(1), at(60)).await;
    identity.register(bea, &passkey(2), at(60)).await;
    identity.register(ana, &passkey(3), at(60)).await;
    let mut held = context(ana).await.unwrap();
    held.credentials
        .sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    assert_eq!(
        held,
        RegistrationContext {
            email: email("ana@example.com"),
            credentials: vec![credential(1), credential(3)],
        }
    );
    assert_eq!(context(bea).await.unwrap().credentials, [credential(2)]);

    let nobody = asker(UserId::generate(), Uuid::now_v7());
    let unknown = context(nobody).await.unwrap_err();
    assert_eq!(unknown.code(), "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn a_credential_held_already_is_refused_whoever_registers_it() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let bea = identity.asker("bea@example.com", token(2)).await;
    let held = identity.register(ana, &passkey(1), at(60)).await;
    let again = NewPasskey {
        credential_id: credential(1),
        record: record(7),
    };

    for asking in [ana, bea] {
        let refused = identity.try_register(asking, &again, at(120)).await;
        assert_eq!(refused.unwrap_err().code(), "PASSKEY_ALREADY_REGISTERED");
    }
    assert_eq!(
        identity.count("SELECT count(*) FROM barras.passkeys").await,
        1
    );
    assert_eq!(
        identity.passkeys.find(&credential(1)).await.unwrap(),
        Some(held)
    );
}

#[tokio::test]
async fn a_sixth_passkey_of_one_user_is_refused() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let bea = identity.asker("bea@example.com", token(2)).await;
    for n in 1..=5 {
        identity.register(ana, &passkey(n), at(60)).await;
    }

    let refused = identity.try_register(ana, &passkey(6), at(120)).await;
    assert_eq!(refused.unwrap_err().code(), "PASSKEY_LIMIT_REACHED");
    assert_eq!(identity.passkeys_of(ana.user).await, 5);

    identity.register(bea, &passkey(6), at(120)).await;
    assert_eq!(identity.passkeys_of(bea.user).await, 1);
}

#[tokio::test]
async fn two_registrations_at_four_passkeys_add_one_never_two() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    for n in 1..=4 {
        identity.register(ana, &passkey(n), at(60)).await;
    }
    let mut other = identity.connect().await;
    let mut holding = other.begin().await.unwrap();
    sqlx::query("SELECT id FROM barras.users WHERE id = $1 FOR UPDATE")
        .bind(ana.user.as_uuid())
        .execute(&mut *holding)
        .await
        .unwrap();

    // The test holds the user's row until both registrations wait on it, so that each starts
    // before the other ends. Without a lock of its own, a registration would count four and wait
    // at its insert, whose foreign key the test's lock holds too, so both would add one.
    let (five, six) = (passkey(5), passkey(6));
    let (fifth, sixth, ()) = tokio::join!(
        identity.try_register(ana, &five, at(120)),
        identity.try_register(ana, &six, at(120)),
        async {
            identity.wait_for_locks(2).await;
            holding.commit().await.unwrap();
        },
    );

    let mut outcomes =
        [fifth, sixth].map(|outcome| outcome.map_or_else(|error| error.code(), |_| "registered"));
    outcomes.sort_unstable();
    assert_eq!(outcomes, ["PASSKEY_LIMIT_REACHED", "registered"]);
    assert_eq!(identity.passkeys_of(ana.user).await, 5);
}

/// Askers without a live session of their own at `at(0)`, beside `live`, a live asker of
/// ana@example.com: each session ended in its own way, unknown or another person's.
async fn askers_without_a_live_session(identity: &Identity, live: Asker) -> [Asker; 8] {
    let Asker { user: ana, session } = live;
    let live_session = session.as_uuid();
    let (bob, of_bob) = identity.sign_in("bob@example.com", token(2), at(0)).await;
    let [signed_out, idle, absolute] = ended_sessions(identity, "ana@example.com").await;
    let (_, closed) = identity.sign_in("ana@example.com", token(3), at(-60)).await;
    let close = identity
        .sessions
        .close(live, SessionId::from_uuid(closed), at(0), LIFETIMES);
    close.await.unwrap();
    [
        asker(ana, closed),
        asker(ana, signed_out),
        asker(ana, idle),
        asker(ana, absolute),
        asker(ana, Uuid::now_v7()),
        asker(ana, of_bob),
        asker(bob, live_session),
        // Nobody: the person is gone, and their token has not expired yet.
        asker(UserId::generate(), live_session),
    ]
}

#[tokio::test]
async fn a_session_that_is_not_a_live_one_of_the_asker_registers_no_passkey() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;

    for refused in askers_without_a_live_session(&identity, ana).await {
        let error = identity.try_register(refused, &passkey(1), at(0)).await;
        assert_eq!(error.unwrap_err().code(), "SESSION_ENDED", "{refused:?}");
    }

    assert_eq!(
        identity.count("SELECT count(*) FROM barras.passkeys").await,
        0
    );
}

#[tokio::test]
async fn a_session_that_has_ended_is_told_so_before_the_limit() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    for n in 1..=5 {
        identity.register(ana, &passkey(n), at(0)).await;
    }
    identity.sessions.end(token(1), at(30)).await.unwrap();

    let refused = identity.try_register(ana, &passkey(6), at(60)).await;

    assert_eq!(refused.unwrap_err().code(), "SESSION_ENDED");
}

#[tokio::test]
async fn a_registration_stores_its_device_s_name_or_none() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let pixel = DeviceName::parse("Pixel 9").unwrap();

    for (n, name) in [(1, Some(&pixel)), (2, None)] {
        let registration = identity
            .passkeys
            .register(ana, &passkey(n), name, at(0), LIFETIMES)
            .await
            .unwrap();

        let stored: Option<String> =
            sqlx::query_scalar("SELECT device_name FROM barras.passkeys WHERE id = $1")
                .bind(registration.passkey.id.as_uuid())
                .fetch_one(&mut identity.connect().await)
                .await
                .unwrap();
        assert_eq!(stored.as_deref(), name.map(DeviceName::as_str));
    }
}

#[tokio::test]
async fn a_passkey_sign_in_records_no_consent_and_starts_a_session_that_refreshes() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let stored = identity.register(ana, &passkey(1), at(60)).await;
    identity.publish_draft_2().await;

    let signed = identity
        .passkeys
        .sign_in(&stored, None, unnamed(token(5)), at(120))
        .await
        .unwrap();

    assert!(!signed.new_user);
    assert_eq!(signed.account.id, ana.user);
    assert_eq!(signed.account.consent_version, version("draft-1"));
    assert!(!signed.account.consent_current);
    assert_eq!(identity.rows().await, [1, 1, 1, 2]);
    assert_eq!(
        identity.passkeys.find(&credential(1)).await.unwrap(),
        Some(stored.clone())
    );
    assert_eq!(
        identity.passkey_times(stored.id).await,
        (at(60), Some(at(120)))
    );
    let refreshed = identity
        .sessions
        .rotate(token(5), token(6), at(180), LIFETIMES)
        .await;
    let refreshed = rotated(refreshed);
    assert_eq!(refreshed.session, signed.session);
    assert_eq!(refreshed.account.id, ana.user);
}

#[tokio::test]
async fn a_sign_in_whose_passkey_changed_since_it_was_read_starts_no_session() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let stale = identity.register(ana, &passkey(1), at(60)).await;
    identity
        .passkeys
        .sign_in(&stale, Some(&record(1)), unnamed(token(2)), at(120))
        .await
        .unwrap();

    // Two sign-ins read the passkey at once and the first moved its counter: the second would
    // move it back, whether it changes the record or not.
    for changed in [Some(record(2)), None] {
        let refused = identity
            .passkeys
            .sign_in(&stale, changed.as_ref(), unnamed(token(3)), at(180))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "PASSKEY_INVALID");
    }

    assert_eq!(identity.rows().await, [1, 1, 1, 2]);
    let held = identity.passkeys.find(&credential(1)).await.unwrap();
    assert_eq!(held.map(|stored| stored.record), Some(record(1)));
    assert_eq!(
        identity.passkey_times(stale.id).await,
        (at(60), Some(at(120)))
    );
}

#[tokio::test]
async fn a_sign_in_whose_passkey_its_user_no_longer_holds_starts_no_session() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let bea = identity.asker("bea@example.com", token(2)).await;
    let stored = identity.register(ana, &passkey(1), at(60)).await;
    let refuse = async |passkey: &StoredPasskey| {
        let refused = identity
            .passkeys
            .sign_in(passkey, Some(&record(1)), unnamed(token(3)), at(120))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "PASSKEY_INVALID");
    };

    refuse(&StoredPasskey {
        user: bea.user,
        ..stored.clone()
    })
    .await;
    assert_eq!(identity.passkey_times(stored.id).await, (at(60), None));
    sqlx::query("DELETE FROM barras.passkeys")
        .execute(&mut identity.connect().await)
        .await
        .unwrap();
    refuse(&stored).await;

    assert_eq!(identity.rows().await, [2, 2, 2, 2]);
}

#[tokio::test]
async fn the_passkeys_are_listed_the_oldest_first_then_by_id_with_their_last_use() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let bob = identity.asker("bob@example.com", token(2)).await;
    let pixel = DeviceName::parse("Pixel 9").unwrap();
    assert_eq!(identity.passkeys.held(ana.user).await.unwrap(), []);
    identity.register(bob, &passkey(9), at(0)).await;
    let mut younger = [
        identity.register(ana, &passkey(2), at(60)).await,
        identity.register(ana, &passkey(3), at(60)).await,
        identity.register(ana, &passkey(4), at(60)).await,
    ];
    younger.sort_by_key(|stored| stored.id);
    let named = identity
        .passkeys
        .register(ana, &passkey(1), Some(&pixel), at(30), LIFETIMES)
        .await
        .unwrap();
    identity
        .passkeys
        .sign_in(&younger[1], None, unnamed(token(3)), at(120))
        .await
        .unwrap();

    let held = identity.passkeys.held(ana.user).await.unwrap();

    let expected = |id, device_name, created_at, last_used_at| HeldPasskey {
        id,
        device_name,
        created_at,
        last_used_at,
    };
    assert_eq!(
        held,
        [
            expected(named.passkey.id, Some(pixel), at(30), None),
            expected(younger[0].id, None, at(60), None),
            expected(younger[1].id, None, at(60), Some(at(120))),
            expected(younger[2].id, None, at(60), None),
        ]
    );
}

#[tokio::test]
async fn the_passkeys_list_reads_the_primary() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let stored = identity.register(ana, &passkey(1), at(0)).await;
    let passkeys = PasskeyRepository::new(&identity.pools_without_a_replica());

    let held = passkeys.held(ana.user).await.unwrap();

    assert_eq!(
        held.iter().map(|held| held.id).collect::<Vec<_>>(),
        [stored.id]
    );
}

#[tokio::test]
async fn a_removed_passkey_signs_nobody_in_and_its_person_keeps_their_sessions() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let only = identity.register(ana, &passkey(1), at(0)).await;
    let signed = identity
        .passkeys
        .sign_in(&only, None, unnamed(token(2)), at(60));
    signed.await.unwrap();

    let remove = || identity.passkeys.remove(ana, only.id, at(120), LIFETIMES);
    assert_eq!(remove().await.map_err(|error| error.code()), Ok(()));

    assert_eq!(identity.passkeys.held(ana.user).await.unwrap(), []);
    assert_eq!(identity.passkeys.find(&credential(1)).await.unwrap(), None);
    let refused = identity
        .passkeys
        .sign_in(&only, None, unnamed(token(3)), at(120))
        .await;
    assert_eq!(refused.unwrap_err().code(), "PASSKEY_INVALID");
    assert_eq!(remove().await.unwrap_err().code(), "PASSKEY_NOT_FOUND");
    let live = identity.sessions.live(ana.user, at(120), LIFETIMES).await;
    assert_eq!(live.unwrap().len(), 2);
}

#[tokio::test]
async fn a_passkey_the_asker_does_not_hold_is_not_found_and_stays() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let bob = identity.asker("bob@example.com", token(2)).await;
    identity.register(ana, &passkey(1), at(0)).await;
    let of_bob = identity.register(bob, &passkey(2), at(0)).await;

    for unheld in [of_bob.id, PasskeyId::generate()] {
        let refused = identity
            .passkeys
            .remove(ana, unheld, at(60), LIFETIMES)
            .await;
        assert_eq!(refused.unwrap_err().code(), "PASSKEY_NOT_FOUND");
    }

    assert_eq!(identity.passkeys_of(ana.user).await, 1);
    assert_eq!(identity.passkeys_of(bob.user).await, 1);
}

#[tokio::test]
async fn a_session_that_is_not_a_live_one_of_the_asker_removes_no_passkey() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let stored = identity.register(ana, &passkey(1), at(0)).await;

    for refused in askers_without_a_live_session(&identity, ana).await {
        for target in [stored.id, PasskeyId::generate()] {
            let error = identity
                .passkeys
                .remove(refused, target, at(0), LIFETIMES)
                .await;
            assert_eq!(error.unwrap_err().code(), "SESSION_ENDED", "{refused:?}");
        }
    }

    assert_eq!(identity.passkeys_of(ana.user).await, 1);
}

#[tokio::test]
async fn a_request_ends_every_live_session_of_its_person_and_leaves_the_deletion_pending() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let (_, other) = identity.sign_in("ana@example.com", token(2), at(0)).await;
    let (bob, of_bob) = identity.sign_in("bob@example.com", token(3), at(0)).await;
    let [signed_out, idle, absolute] = ended_sessions(&identity, "ana@example.com").await;

    let requested = identity.request(ana, due(30), at(60)).await.unwrap();

    let expected = Requested {
        due_at: due(30),
        apple_linked: false,
    };
    assert_eq!(requested, expected);
    for ended in [ana.session.as_uuid(), other] {
        assert_eq!(
            identity.revocation(ended).await,
            (Some(at(60)), Some("account_deletion".to_owned()))
        );
    }
    assert_eq!(
        identity.revocation(signed_out).await,
        (Some(at(-30)), Some("sign_out".to_owned()))
    );
    for untouched in [of_bob, idle, absolute] {
        assert_eq!(identity.revocation(untouched).await, (None, None));
    }
    let (_, address, requested_at, due_at, warned_at) =
        identity.pending_of(ana.user).await.unwrap();
    assert_eq!(
        (address, requested_at, due_at, warned_at),
        (vec![1; 32], at(60), due(30), None)
    );
    let me = identity.accounts.me(ana.user).await.unwrap();
    assert_eq!(me.deletion_due_at, Some(due(30)));
    assert_eq!(
        identity.accounts.me(bob).await.unwrap().deletion_due_at,
        None
    );
    assert_eq!(identity.pending_of(bob).await, None);
}

#[tokio::test]
async fn a_second_request_replaces_the_first_and_keeps_its_warning_unless_it_is_due_earlier() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let (id, ..) = identity.pending_of(ana.user).await.unwrap();
    sqlx::query("UPDATE barras.account_deletions SET warned_at = $2 WHERE id = $1")
        .bind(id)
        .bind(at(120))
        .execute(&mut identity.connect().await)
        .await
        .unwrap();

    // Each request is made from a session of its own: the one before ended the asker's.
    let later = identity.asker("ana@example.com", token(2)).await;
    let replaced = identity
        .deletions
        .request(later, digest(2), due(31), at(180), LIFETIMES)
        .await
        .unwrap();
    assert_eq!(replaced.due_at, due(31));
    assert_eq!(
        identity.pending_of(ana.user).await,
        Some((id, vec![2; 32], at(180), due(31), Some(at(120))))
    );

    let earlier = identity.asker("ana@example.com", token(3)).await;
    identity.request(earlier, due(1), at(240)).await.unwrap();
    assert_eq!(
        identity.pending_of(ana.user).await,
        Some((id, vec![1; 32], at(240), due(1), None))
    );
    let rows = identity
        .count("SELECT count(*) FROM barras.account_deletions")
        .await;
    assert_eq!(rows, 1);
    let me = identity.accounts.me(ana.user).await.unwrap();
    assert_eq!(me.deletion_due_at, Some(due(1)));
}

#[tokio::test]
async fn a_cancel_removes_the_pending_deletion_and_a_second_finds_none() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    // A deletion of the same id completed already, which neither the account nor a cancel reads.
    let completed = identity
        .write_deletion(ana.user.as_uuid(), &[1; 32], Some(at(10)))
        .await
        .unwrap();
    identity.request(ana, due(30), at(60)).await.unwrap();
    let again = identity.asker("ana@example.com", token(2)).await;

    let first = identity.deletions.cancel(again, at(120), LIFETIMES).await;
    let second = identity.deletions.cancel(again, at(180), LIFETIMES).await;

    assert!(first.unwrap());
    assert!(!second.unwrap());
    assert_eq!(identity.pending_of(ana.user).await, None);
    let me = identity.accounts.me(ana.user).await.unwrap();
    assert_eq!(me.deletion_due_at, None);
    let left: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM barras.account_deletions")
        .fetch_all(&mut identity.connect().await)
        .await
        .unwrap();
    assert_eq!(left, [completed]);
    assert_eq!(
        identity.revocation(again.session.as_uuid()).await,
        (None, None)
    );
}

#[tokio::test]
async fn a_session_that_is_not_a_live_one_of_the_asker_neither_asks_for_a_deletion_nor_cancels_one()
{
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let refused = askers_without_a_live_session(&identity, ana).await;

    for asker in refused {
        let error = identity.request(asker, due(30), at(60)).await;
        assert_eq!(error.unwrap_err().code(), "SESSION_ENDED", "{asker:?}");
    }
    let deletions = "SELECT count(*) FROM barras.account_deletions";
    assert_eq!(identity.count(deletions).await, 0);
    let ended = "SELECT count(*) FROM barras.sessions WHERE revoked_reason = 'account_deletion'";
    assert_eq!(identity.count(ended).await, 0);

    identity.request(ana, due(30), at(60)).await.unwrap();
    // The request ended the asker's own session too.
    for asker in refused.into_iter().chain([ana]) {
        let error = identity.deletions.cancel(asker, at(120), LIFETIMES).await;
        assert_eq!(error.unwrap_err().code(), "SESSION_ENDED", "{asker:?}");
    }
    let pending = identity.pending_of(ana.user).await;
    assert_eq!(pending.map(|(.., due_at, _)| due_at), Some(due(30)));
}

#[tokio::test]
async fn a_request_tells_whether_its_person_signs_in_with_apple() {
    let identity = Identity::start().await;
    let by_apple = apple("001.a", Some("ana@example.com"));
    let by_apple = identity.sign_in_with(&by_apple, token(1), at(0)).await;
    let by_google = google("g-1", Some("bob@gmail.com"));
    let by_google = identity.sign_in_with(&by_google, token(2), at(0)).await;
    let by_code = identity.asker("cy@example.com", token(3)).await;
    let linked = identity.asker("dee@example.com", token(4)).await;
    let link = apple("001.d", Some("dee@example.com"));
    identity.sign_in_with(&link, token(5), at(0)).await.unwrap();
    let signed = |signed: Result<SignedUpOrIn, IdentityError>| {
        let signed = signed.unwrap();
        Asker {
            user: signed.account.id,
            session: signed.session,
        }
    };

    for (n, (person, apple_linked)) in [
        (signed(by_apple), true),
        (signed(by_google), false),
        (by_code, false),
        (linked, true),
    ]
    .into_iter()
    .enumerate()
    {
        let n = u8::try_from(n).unwrap();
        let requested = identity
            .deletions
            .request(person, digest(n), due(30), at(60), LIFETIMES)
            .await
            .unwrap();
        assert_eq!(requested.apple_linked, apple_linked, "{person:?}");
    }
}

#[tokio::test]
async fn every_account_the_stores_answer_tells_when_its_deletion_is_due() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let stored = identity.register(ana, &passkey(1), at(10)).await;
    let by_apple = apple("001.a", Some("ana@example.com"));
    identity
        .sign_in_with(&by_apple, token(2), at(20))
        .await
        .unwrap();
    let (bob, _) = identity.sign_in("bob@example.com", token(3), at(20)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();

    let me = identity.accounts.me(ana.user).await.unwrap();
    let address = email("ana@example.com");
    let by_code = identity
        .accounts
        .sign_up_or_in(&address, &version("draft-1"), unnamed(token(4)), at(120))
        .await
        .unwrap();
    let by_apple = identity.sign_in_with(&by_apple, token(5), at(120)).await;
    let by_passkey = identity
        .passkeys
        .sign_in(&stored, None, unnamed(token(6)), at(120))
        .await
        .unwrap();
    let refreshed = identity
        .sessions
        .rotate(token(6), token(7), at(180), LIFETIMES)
        .await;
    identity.publish_draft_2().await;
    let accepted = identity
        .accounts
        .accept(ana.user, &version("draft-2"), at(180))
        .await
        .unwrap();

    for account in [
        me,
        by_code.account,
        by_apple.unwrap().account,
        by_passkey.account,
        rotated(refreshed).account,
        accepted,
    ] {
        assert_eq!(account.id, ana.user);
        assert_eq!(account.deletion_due_at, Some(due(30)));
    }
    let of_bob = identity.accounts.me(bob).await.unwrap();
    assert_eq!(of_bob.deletion_due_at, None);
}

#[tokio::test]
async fn the_deletions_kept_under_an_address_come_the_oldest_first_with_their_consents() {
    let identity = Identity::start().await;
    identity.publish_draft_2().await;
    let (first, second) = (Uuid::now_v7(), Uuid::now_v7());
    identity
        .write_deletion(second, &[7; 32], Some(at(200)))
        .await
        .unwrap();
    identity
        .write_deletion(first, &[7; 32], Some(at(100)))
        .await
        .unwrap();
    identity.retain_consent(second, "draft-2", at(50)).await;
    identity.retain_consent(second, "draft-1", at(10)).await;
    // Neither a deletion still pending under the digest nor one completed under another.
    identity
        .write_deletion(Uuid::now_v7(), &[7; 32], None)
        .await
        .unwrap();
    let elsewhere = Uuid::now_v7();
    identity
        .write_deletion(elsewhere, &[8; 32], Some(at(50)))
        .await
        .unwrap();
    identity.retain_consent(elsewhere, "draft-1", at(5)).await;
    // The primary: the store asks it, so that a deletion just completed is there.
    let deletions = DeletionRepository::new(&identity.pools_without_a_replica());

    let kept = deletions.retained(&digest(7)).await.unwrap();

    let consent = |name: &str, accepted_at| RetainedConsent {
        version: version(name),
        accepted_at,
    };
    let expected = [
        RetainedProof {
            deleted_at: at(100),
            consents: Vec::new(),
        },
        RetainedProof {
            deleted_at: at(200),
            consents: vec![consent("draft-1", at(10)), consent("draft-2", at(50))],
        },
    ];
    assert_eq!(kept, expected);
    let unseen = deletions.retained(&digest(9)).await.unwrap();
    assert!(unseen.is_empty(), "{unseen:?}");
}

#[tokio::test]
async fn the_table_holds_one_pending_deletion_a_person_and_digests_of_32_bytes() {
    let identity = Identity::start().await;
    let ana = Uuid::now_v7();
    identity.write_deletion(ana, &[1; 32], None).await.unwrap();

    let second = identity
        .write_deletion(ana, &[1; 32], None)
        .await
        .unwrap_err();
    let refusal = second.as_database_error().unwrap();
    assert_eq!(refusal.code().as_deref(), Some("23505"));
    assert_eq!(
        refusal.constraint(),
        Some("account_deletions_pending_user_id_idx")
    );

    // Completed deletions of the same id beside it, and another person's under the same digest.
    for completed_at in [Some(at(100)), Some(at(200))] {
        let completed = identity.write_deletion(ana, &[1; 32], completed_at).await;
        completed.unwrap();
    }
    let bob = identity
        .write_deletion(Uuid::now_v7(), &[1; 32], None)
        .await;
    bob.unwrap();

    for length in [0, 31, 33] {
        let digest = vec![1; length];
        let refused = identity
            .write_deletion(Uuid::now_v7(), &digest, None)
            .await
            .unwrap_err();
        let refusal = refused.as_database_error().unwrap();
        assert_eq!(refusal.code().as_deref(), Some("23514"), "{length}");
        assert_eq!(
            refusal.constraint(),
            Some("account_deletions_address_digest_check"),
            "{length}"
        );
    }
}

#[tokio::test]
async fn of_two_requests_at_once_from_two_sessions_of_one_person_one_is_made() {
    let identity = Identity::start().await;
    let one = identity.asker("ana@example.com", token(1)).await;
    let other = identity.asker("ana@example.com", token(2)).await;
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    sqlx::query("SELECT id FROM barras.users WHERE id = $1 FOR UPDATE")
        .bind(one.user.as_uuid())
        .execute(&mut *held)
        .await
        .unwrap();

    // Both wait on the person's row before either goes on, so that the second has to see what the
    // first wrote while it waited.
    let both = async {
        tokio::join!(
            identity.request(one, due(30), at(60)),
            identity.request(other, due(1), at(60)),
            async {
                identity.wait_for_locks(2).await;
                held.rollback().await.unwrap();
            }
        )
    };
    let (by_one, by_other, ()) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("neither waits without end");

    let (made, refused) = if by_one.is_ok() {
        (by_one, by_other)
    } else {
        (by_other, by_one)
    };
    assert_eq!(refused.unwrap_err().code(), "SESSION_ENDED");
    let made = made.unwrap();
    let pending = identity.pending_of(one.user).await;
    assert_eq!(pending.map(|(.., due_at, _)| due_at), Some(made.due_at));
    for session in [one.session, other.session] {
        assert_eq!(
            identity.revocation(session.as_uuid()).await,
            (Some(at(60)), Some("account_deletion".to_owned()))
        );
    }
}

/// Counts the rows of `$1` in each table of the deletion's path, as `int_cascade` walks it.
const A_PERSON_S_ROWS: [&str; 12] = [
    "SELECT count(*) FROM barras.users WHERE id = $1",
    "SELECT count(*) FROM barras.user_identities WHERE user_id = $1",
    "SELECT count(*) FROM barras.sessions WHERE user_id = $1",
    "SELECT count(*) FROM barras.refresh_tokens WHERE session_id IN \
     (SELECT id FROM barras.sessions WHERE user_id = $1)",
    "SELECT count(*) FROM barras.user_consents WHERE user_id = $1",
    "SELECT count(*) FROM barras.passkeys WHERE user_id = $1",
    "SELECT count(*) FROM barras.user_settings WHERE user_id = $1",
    "SELECT count(*) FROM barras.financial_profiles WHERE user_id = $1",
    "SELECT count(*) FROM barras.accounts WHERE user_id = $1",
    "SELECT count(*) FROM barras.investments WHERE user_id = $1",
    "SELECT count(*) FROM barras.investment_movements WHERE user_id = $1",
    "SELECT count(*) FROM barras.capital_snapshots WHERE user_id = $1",
];

/// Every lock a transaction can hold on a person's row, from the weakest: a capital write takes
/// the first by its foreign key, a checked write of identity the third.
const HOLDS_OF_A_PERSON: [&str; 4] = [
    "SELECT id FROM barras.users WHERE id = $1 FOR KEY SHARE",
    "SELECT id FROM barras.users WHERE id = $1 FOR SHARE",
    "SELECT id FROM barras.users WHERE id = $1 FOR NO KEY UPDATE",
    "SELECT id FROM barras.users WHERE id = $1 FOR UPDATE",
];

#[tokio::test]
async fn a_purge_deletes_its_person_whole_and_keeps_the_consents_they_gave() {
    let identity = Identity::start().await;
    identity.publish_draft_2().await;
    let ana = identity.everywhere("ana@example.com", 1).await;
    let bob = identity.everywhere("bob@example.com", 11).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let warned = Warned {
        user: ana.user,
        requested_at: at(60),
        due_at: due(30),
        new_due_at: due(30),
        at: at(120),
    };
    assert!(identity.deletions.mark_warned(warned).await.unwrap());
    let ana_s_rows = identity.rows_of(ana.user).await;
    assert!(ana_s_rows.iter().all(|&rows| rows > 0), "{ana_s_rows:?}");
    let accepted = identity.accepted_by(ana.user).await;
    assert_eq!(accepted.len(), 2);
    let bob_s_rows = identity.rows_of(bob.user).await;

    let purge = identity.deletions.purge(ana.user, due(30)).await.unwrap();

    let address = email("ana@example.com");
    assert_eq!(
        purge,
        Purge::Deleted {
            address,
            warned: true
        }
    );
    assert_eq!(identity.rows_of(ana.user).await, [0; 12]);
    assert_eq!(identity.rows_of(bob.user).await, bob_s_rows);
    let tokens = "SELECT count(*) FROM barras.refresh_tokens";
    assert_eq!(identity.count(tokens).await, bob_s_rows[3]);
    let kept = identity.deletions.retained(&digest(1)).await.unwrap();
    let proof = RetainedProof {
        deleted_at: due(30),
        consents: accepted,
    };
    assert_eq!(kept, [proof]);
    assert_eq!(identity.pending_of(ana.user).await, None);
}

#[tokio::test]
async fn after_a_purge_its_person_s_sessions_have_ended_and_its_deletion_stays_completed() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let again = identity.asker("ana@example.com", token(2)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();

    // Never warned: it goes once its grace is over too.
    let purge = identity.deletions.purge(ana.user, due(30)).await.unwrap();

    let address = email("ana@example.com");
    assert_eq!(
        purge,
        Purge::Deleted {
            address,
            warned: false
        }
    );
    let stranger = asker(ana.user, Uuid::now_v7());
    for asker in [ana, again, stranger] {
        let request = identity.request(asker, due(31), at(120)).await;
        assert_eq!(request.unwrap_err().code(), "SESSION_ENDED", "{asker:?}");
        let cancel = identity.deletions.cancel(asker, at(120), LIFETIMES).await;
        assert_eq!(cancel.unwrap_err().code(), "SESSION_ENDED", "{asker:?}");
    }
    let me = identity.accounts.me(ana.user).await;
    assert_eq!(me.unwrap_err().code(), "SESSION_ENDED");
    let completed = vec![(ana.user.as_uuid(), Some(due(30)))];
    assert_eq!(identity.deletion_rows().await, completed);
    let purge = identity.deletions.purge(ana.user, due(31)).await.unwrap();
    assert_eq!(purge, Purge::Passed);
    assert_eq!(identity.deletion_rows().await, completed);
}

#[tokio::test]
async fn a_purge_passes_a_person_whom_another_transaction_holds_and_never_waits() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let pending = identity.pending_of(ana.user).await;

    for hold in HOLDS_OF_A_PERSON {
        let mut holder = identity.connect().await;
        let mut held = holder.begin().await.unwrap();
        sqlx::query(hold)
            .bind(ana.user.as_uuid())
            .execute(&mut *held)
            .await
            .unwrap();

        let purge = identity.deletions.purge(ana.user, due(30));
        let purge = tokio::time::timeout(std::time::Duration::from_secs(2), purge)
            .await
            .expect(hold);

        assert_eq!(purge.unwrap(), Purge::Passed, "{hold}");
        held.rollback().await.unwrap();
        assert_eq!(identity.pending_of(ana.user).await, pending, "{hold}");
    }
    let purge = identity.deletions.purge(ana.user, due(30)).await.unwrap();
    let address = email("ana@example.com");
    assert_eq!(
        purge,
        Purge::Deleted {
            address,
            warned: false
        }
    );
}

#[tokio::test]
async fn a_purge_leaves_a_deletion_made_again_or_cancelled_since_the_job_read_it() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(8), at(60)).await.unwrap();
    let again = identity.asker("ana@example.com", token(2)).await;
    identity.request(again, due(30), at(120)).await.unwrap();
    let pending = identity.pending_of(ana.user).await;

    // Read by the job as due at `due(8)`, then made again for later.
    let made_again = identity.deletions.purge(ana.user, due(8)).await.unwrap();

    assert_eq!(made_again, Purge::NotDue);
    assert_eq!(identity.pending_of(ana.user).await, pending);
    let last = identity.asker("ana@example.com", token(3)).await;
    assert!(
        identity
            .deletions
            .cancel(last, at(180), LIFETIMES)
            .await
            .unwrap()
    );
    let cancelled = identity.deletions.purge(ana.user, due(30)).await.unwrap();
    assert_eq!(cancelled, Purge::NotDue);
    assert_eq!(identity.rows_of(ana.user).await[0], 1);
    assert!(identity.deletion_rows().await.is_empty());
}

#[tokio::test]
async fn the_job_reads_the_deletions_to_warn_and_those_that_may_go_in_keyset_pages() {
    let identity = Identity::start().await;
    let now = due(30);
    let second = Duration::seconds(1);
    // Requested, due, warned, completed: each on a side of a rule, `UNWARNED_GRACE` included.
    let deletions = [
        (at(0), due(30), None, None),
        (at(0), due(30), Some(at(30)), None),
        (due(23), due(29), None, None),
        (due(23) + second, due(29), None, None),
        (at(10), due(30) + second, Some(at(30)), None),
        (at(0), due(1), Some(at(30)), Some(due(2))),
        (at(5), due(29), None, None),
        (at(0), due(40), None, None),
    ];
    let mut to_warn = Vec::new();
    let mut may_go = Vec::new();
    for (n, (requested_at, due_at, warned_at, completed_at)) in (1_u8..).zip(deletions) {
        let address = format!("person{n}@example.com");
        let user = identity.asker(&address, token(n)).await.user;
        identity
            .write_deletion_as(user, requested_at, due_at, warned_at, completed_at)
            .await;
        if completed_at.is_some() {
            continue;
        }
        if warned_at.is_none() {
            to_warn.push(UnwarnedDeletion {
                user,
                address: email(&address),
                requested_at,
                due_at,
            });
        }
        let pending = deletion::PendingDeletion {
            requested_at,
            due_at,
            warned_at,
        };
        if deletion::may_go(&pending, now) {
            let warned = warned_at.is_some();
            may_go.push(DueDeletion {
                user,
                due_at,
                warned,
            });
        }
    }
    to_warn.sort_by_key(|deletion| (deletion.requested_at, deletion.user));
    may_go.sort_by_key(|deletion| (deletion.due_at, deletion.user));
    assert_eq!((to_warn.len(), may_go.len()), (5, 4));

    let mut pages = Vec::new();
    let mut after = None;
    loop {
        let page = identity.deletions.unwarned(after, 2).await.unwrap();
        let Some(last) = page.last() else { break };
        after = Some((last.requested_at, last.user));
        pages.push(page);
    }
    let sizes: Vec<usize> = pages.iter().map(Vec::len).collect();
    assert_eq!(sizes, [2, 2, 1]);
    assert_eq!(pages.concat(), to_warn);

    let mut pages = Vec::new();
    let mut after = None;
    loop {
        let page = identity.deletions.due(now, after, 2).await.unwrap();
        let Some(last) = page.last() else { break };
        after = Some((last.due_at, last.user));
        pages.push(page);
    }
    let sizes: Vec<usize> = pages.iter().map(Vec::len).collect();
    assert_eq!(sizes, [2, 2]);
    assert_eq!(pages.concat(), may_go);
}

#[tokio::test]
async fn a_warning_is_marked_only_on_the_deletion_as_the_job_read_it() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(1), at(60)).await.unwrap();
    let again = identity.asker("ana@example.com", token(2)).await;
    identity.request(again, due(1), at(90)).await.unwrap();
    let new_due_at = deletion::warned_due(due(1), at(120));
    let read_before = Warned {
        user: ana.user,
        requested_at: at(60),
        due_at: due(1),
        new_due_at,
        at: at(120),
    };

    let before = identity.deletions.mark_warned(read_before).await.unwrap();

    assert!(!before, "made again since it was read");
    let warned_at = identity
        .pending_of(ana.user)
        .await
        .map(|(.., warned_at)| warned_at);
    assert_eq!(warned_at, Some(None));
    let read = Warned {
        requested_at: at(90),
        ..read_before
    };
    assert!(identity.deletions.mark_warned(read).await.unwrap());
    let marked = identity.pending_of(ana.user).await;
    let marked =
        marked.map(|(_, _, requested_at, due_at, warned_at)| (requested_at, due_at, warned_at));
    assert_eq!(marked, Some((at(90), new_due_at, Some(at(120)))));
    assert!(
        !identity.deletions.mark_warned(read).await.unwrap(),
        "its due time moved"
    );
    let last = identity.asker("ana@example.com", token(3)).await;
    assert!(
        identity
            .deletions
            .cancel(last, at(180), LIFETIMES)
            .await
            .unwrap()
    );
    let cancelled = Warned {
        due_at: new_due_at,
        ..read
    };
    assert!(!identity.deletions.mark_warned(cancelled).await.unwrap());
    assert!(identity.deletion_rows().await.is_empty());
}

#[tokio::test]
async fn of_a_cancel_and_a_purge_at_once_the_cancel_first_leaves_the_person_whole() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let again = identity.asker("ana@example.com", token(2)).await;
    let rows = identity.rows_of(ana.user).await;
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    identity.hold_the_deletion(&mut held, ana.user).await;

    // The cancel holds the person and waits on the deletion; the purge comes while it waits.
    let both = async {
        tokio::join!(
            identity.deletions.cancel(again, at(120), LIFETIMES),
            async {
                identity.wait_for_a_lock().await;
                let purge = identity.deletions.purge(ana.user, due(30)).await;
                held.rollback().await.unwrap();
                purge
            }
        )
    };
    let (cancel, purge) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("neither waits without end");

    assert!(cancel.unwrap());
    assert_eq!(purge.unwrap(), Purge::Passed);
    let later = identity.deletions.purge(ana.user, due(30)).await.unwrap();
    assert_eq!(later, Purge::NotDue);
    assert_eq!(identity.rows_of(ana.user).await, rows);
    assert!(identity.deletion_rows().await.is_empty());
}

#[tokio::test]
async fn of_a_cancel_and_a_purge_at_once_the_purge_first_deletes_the_person_whole() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let again = identity.asker("ana@example.com", token(2)).await;
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    identity.hold_the_deletion(&mut held, ana.user).await;

    // The purge holds the person and waits on the deletion; the cancel waits on the person.
    let both = async {
        tokio::join!(identity.deletions.purge(ana.user, due(30)), async {
            identity.wait_for_a_lock().await;
            let cancel = identity.deletions.cancel(again, at(120), LIFETIMES);
            let release = async {
                identity.wait_for_locks(2).await;
                held.rollback().await.unwrap();
            };
            tokio::join!(cancel, release).0
        })
    };
    let (purge, cancel) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("neither waits without end");

    let address = email("ana@example.com");
    assert_eq!(
        purge.unwrap(),
        Purge::Deleted {
            address,
            warned: false
        }
    );
    assert_eq!(cancel.unwrap_err().code(), "SESSION_ENDED");
    assert_eq!(identity.rows_of(ana.user).await, [0; 12]);
    let completed = vec![(ana.user.as_uuid(), Some(due(30)))];
    assert_eq!(identity.deletion_rows().await, completed);
}

/// The day after the one `everywhere` writes a snapshot of, so that a batch finds everyone due.
const SNAPSHOT_DAY: Date = date!(2026 - 12 - 19);

#[tokio::test]
async fn of_a_snapshot_batch_and_a_purge_at_once_the_purge_first_leaves_the_person_out() {
    let identity = Identity::start().await;
    identity.publish_draft_2().await;
    let ana = identity.everywhere("ana@example.com", 1).await;
    let bob = identity.everywhere("bob@example.com", 11).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    identity.hold_the_deletion(&mut held, ana.user).await;

    // The purge holds the person and waits on the deletion; the batch passes over the person and
    // ends while the purge still holds them.
    let both = async {
        tokio::join!(identity.deletions.purge(ana.user, due(30)), async {
            identity.wait_for_a_lock().await;
            let batch = identity.snapshots.record(SNAPSHOT_DAY, &[], None).await;
            held.rollback().await.unwrap();
            batch
        })
    };
    let (purge, batch) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("neither waits without end");

    let address = email("ana@example.com");
    assert_eq!(
        purge.unwrap(),
        Purge::Deleted {
            address,
            warned: false
        }
    );
    // Bob's account in `bank` and his investment in `crypto`, both in COP.
    let written = SnapshotBatch {
        last: Some(bob.user),
        rows: 2,
        left_out: 0,
    };
    assert_eq!(batch.unwrap(), written);
    assert_eq!(identity.rows_of(ana.user).await, [0; 12]);
}

#[tokio::test]
async fn of_a_snapshot_batch_and_a_purge_at_once_the_batch_first_keeps_the_person_for_the_next_purge()
 {
    let identity = Identity::start().await;
    identity.publish_draft_2().await;
    let mut people = [
        (
            identity.everywhere("ana@example.com", 1).await,
            "ana@example.com",
        ),
        (
            identity.everywhere("bob@example.com", 11).await,
            "bob@example.com",
        ),
    ];
    people.sort_by_key(|(asker, _)| asker.user.as_uuid());
    let [(first, address), (second, _)] = people;
    identity.request(first, due(30), at(60)).await.unwrap();
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    // A row of the batch's own key, not committed: the batch waits on it to know if it conflicts.
    sqlx::query(
        "INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount) \
         VALUES ($1, $2, 'bank', 'COP', 1)",
    )
    .bind(second.user.as_uuid())
    .bind(SNAPSHOT_DAY)
    .execute(&mut *held)
    .await
    .unwrap();

    // The batch holds both people and waits on that row; the purge passes the first.
    let both = async {
        tokio::join!(identity.snapshots.record(SNAPSHOT_DAY, &[], None), async {
            identity.wait_for_a_lock().await;
            let purge = identity.deletions.purge(first.user, due(30)).await;
            held.rollback().await.unwrap();
            purge
        })
    };
    let (batch, purge) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("neither waits without end");

    assert_eq!(purge.unwrap(), Purge::Passed);
    let written = SnapshotBatch {
        last: Some(second.user),
        rows: 4,
        left_out: 0,
    };
    assert_eq!(batch.unwrap(), written);
    let second_s_rows = identity.rows_of(second.user).await;
    // The day `everywhere` wrote and the batch's two.
    assert_eq!(second_s_rows[11], 3);
    let purge = identity.deletions.purge(first.user, due(30)).await.unwrap();
    let address = email(address);
    assert_eq!(
        purge,
        Purge::Deleted {
            address,
            warned: false
        }
    );
    assert_eq!(identity.rows_of(first.user).await, [0; 12]);
    assert_eq!(identity.rows_of(second.user).await, second_s_rows);
}

/// Keeps every session from starting, and holds nothing of a person's: a sign-in waits on it once
/// it has read its user.
const HOLD_THE_SESSIONS: &str = "LOCK TABLE barras.sessions IN SHARE MODE";

/// The purge of a person whose address is `ana@example.com`, who was never warned.
fn ana_purged() -> Purge {
    Purge::Deleted {
        address: email("ana@example.com"),
        warned: false,
    }
}

#[tokio::test]
async fn of_an_email_sign_in_and_a_purge_at_once_the_purge_first_signs_a_new_person_up() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let (address, draft) = (email("ana@example.com"), version("draft-1"));

    // The purge holds the person and waits on the deletion; the sign-in waits on the person.
    let sign_in = identity
        .accounts
        .sign_up_or_in(&address, &draft, unnamed(token(2)), at(120));
    let (purge, signed) = identity.purge_first(ana.user, sign_in).await;

    assert_eq!(purge.unwrap(), ana_purged());
    let signed = signed.unwrap();
    assert!(signed.new_user);
    assert_ne!(signed.account.id, ana.user);
    assert_eq!(identity.rows_of(ana.user).await, [0; 12]);
    assert_eq!(identity.rows().await, [1, 1, 1, 1]);
}

#[tokio::test]
async fn of_an_email_sign_in_and_a_purge_at_once_the_sign_in_first_keeps_the_person_whole() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let mut rows = identity.rows_of(ana.user).await;
    let (address, draft) = (email("ana@example.com"), version("draft-1"));

    // The sign-in holds the person and waits to start its session; the purge passes them.
    let sign_in = identity
        .accounts
        .sign_up_or_in(&address, &draft, unnamed(token(2)), at(120));
    let (signed, purge) = identity
        .purge_second(ana.user, HOLD_THE_SESSIONS, sign_in)
        .await;

    assert_eq!(purge.unwrap(), Purge::Passed);
    let signed = signed.unwrap();
    assert!(!signed.new_user);
    assert_eq!(signed.account.id, ana.user);
    assert!(identity.pending_of(ana.user).await.is_some());
    // The sign-in's session and its token.
    rows[2] += 1;
    rows[3] += 1;
    assert_eq!(identity.rows_of(ana.user).await, rows);
}

#[tokio::test]
async fn of_a_provider_sign_in_by_subject_and_a_purge_at_once_the_purge_first_makes_a_new_user() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let by_apple = apple("001.1", Some("ana@example.com"));
    identity
        .sign_in_with(&by_apple, token(2), at(10))
        .await
        .unwrap();
    identity.request(ana, due(30), at(60)).await.unwrap();

    // The purge holds the person and waits on the deletion; the sign-in, which finds the person
    // by the subject, waits on them.
    let sign_in = identity.sign_in_with(&by_apple, token(3), at(120));
    let (purge, signed) = identity.purge_first(ana.user, sign_in).await;

    assert_eq!(purge.unwrap(), ana_purged());
    let signed = signed.unwrap();
    assert!(signed.new_user);
    assert_ne!(signed.account.id, ana.user);
    assert_eq!(identity.rows_of(ana.user).await, [0; 12]);
    assert_eq!(
        identity.identities_of("001.1").await,
        [held_by("apple", signed.account.id, "ana@example.com")]
    );
}

#[tokio::test]
async fn of_a_provider_sign_in_by_address_and_a_purge_at_once_the_purge_first_makes_a_new_user() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@gmail.com", token(1)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let by_google = google("100.1", Some("ana@gmail.com"));

    // The purge holds the person and waits on the deletion; the sign-in, whose subject is new,
    // finds the person by the address and waits on them.
    let sign_in = identity.sign_in_with(&by_google, token(2), at(120));
    let (purge, signed) = identity.purge_first(ana.user, sign_in).await;

    let address = email("ana@gmail.com");
    assert_eq!(
        purge.unwrap(),
        Purge::Deleted {
            address,
            warned: false
        }
    );
    let signed = signed.unwrap();
    assert!(signed.new_user);
    assert_ne!(signed.account.id, ana.user);
    assert_eq!(identity.rows_of(ana.user).await, [0; 12]);
    assert_eq!(
        identity.identities_of("100.1").await,
        [held_by("google", signed.account.id, "ana@gmail.com")]
    );
}

#[tokio::test]
async fn of_a_provider_sign_in_and_a_purge_at_once_the_sign_in_first_keeps_the_person_whole() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let by_apple = apple("001.1", Some("ana@example.com"));
    identity
        .sign_in_with(&by_apple, token(2), at(10))
        .await
        .unwrap();
    identity.request(ana, due(30), at(60)).await.unwrap();
    let mut rows = identity.rows_of(ana.user).await;

    // The sign-in holds the person it found by the subject and waits to start its session; the
    // purge passes them.
    let sign_in = identity.sign_in_with(&by_apple, token(3), at(120));
    let (signed, purge) = identity
        .purge_second(ana.user, HOLD_THE_SESSIONS, sign_in)
        .await;

    assert_eq!(purge.unwrap(), Purge::Passed);
    let signed = signed.unwrap();
    assert!(!signed.new_user);
    assert_eq!(signed.account.id, ana.user);
    assert!(identity.pending_of(ana.user).await.is_some());
    // The sign-in's session and its token.
    rows[2] += 1;
    rows[3] += 1;
    assert_eq!(identity.rows_of(ana.user).await, rows);
}

#[tokio::test]
async fn of_a_passkey_sign_in_and_a_purge_at_once_the_purge_first_refuses_the_passkey() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let stored = identity.register(ana, &passkey(1), at(30)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let moved = record(1);

    // The purge holds the person and waits on the deletion; the sign-in waits on the person.
    let sign_in = identity
        .passkeys
        .sign_in(&stored, Some(&moved), unnamed(token(2)), at(120));
    let (purge, signed) = identity.purge_first(ana.user, sign_in).await;

    assert_eq!(purge.unwrap(), ana_purged());
    assert_eq!(signed.unwrap_err().code(), "PASSKEY_INVALID");
    assert_eq!(identity.rows_of(ana.user).await, [0; 12]);
}

#[tokio::test]
async fn of_a_passkey_sign_in_and_a_purge_at_once_the_sign_in_first_keeps_the_person_whole() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    let stored = identity.register(ana, &passkey(1), at(30)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    let mut rows = identity.rows_of(ana.user).await;
    let moved = record(1);

    // The sign-in holds the person and waits on their passkey; the purge passes them.
    let sign_in = identity
        .passkeys
        .sign_in(&stored, Some(&moved), unnamed(token(2)), at(120));
    let hold = "SELECT id FROM barras.passkeys FOR UPDATE";
    let (signed, purge) = identity.purge_second(ana.user, hold, sign_in).await;

    assert_eq!(purge.unwrap(), Purge::Passed);
    assert_eq!(signed.unwrap().account.id, ana.user);
    assert!(identity.pending_of(ana.user).await.is_some());
    // The sign-in's session and its token.
    rows[2] += 1;
    rows[3] += 1;
    assert_eq!(identity.rows_of(ana.user).await, rows);
}

#[tokio::test]
async fn of_a_refresh_and_a_purge_at_once_the_refresh_first_holds_the_purge_and_loses_its_token() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    // The request ended every session; the person signs in again.
    identity.sign_in("ana@example.com", token(2), at(90)).await;
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    sqlx::query("SELECT sha256 FROM barras.refresh_tokens FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();

    // The refresh holds its session and waits to replace its token; the purge holds the person
    // and waits on the session.
    let both = async {
        tokio::join!(
            identity
                .sessions
                .rotate(token(2), token(3), at(120), LIFETIMES),
            async {
                identity.wait_for_a_lock().await;
                let purge = identity.deletions.purge(ana.user, due(30));
                let release = async {
                    identity.wait_for_locks(2).await;
                    held.rollback().await.unwrap();
                };
                tokio::join!(purge, release).0
            }
        )
    };
    let (refreshed, purge) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("neither waits without end");

    assert_eq!(rotated(refreshed).account.id, ana.user);
    assert_eq!(purge.unwrap(), ana_purged());
    assert_eq!(identity.rows_of(ana.user).await, [0; 12]);
    let tokens = identity
        .count("SELECT count(*) FROM barras.refresh_tokens")
        .await;
    assert_eq!(tokens, 0);
}

#[tokio::test]
async fn of_a_refresh_and_a_purge_at_once_the_purge_first_lets_it_by_and_then_refuses_its_token() {
    let identity = Identity::start().await;
    let ana = identity.asker("ana@example.com", token(1)).await;
    identity.request(ana, due(30), at(60)).await.unwrap();
    // The request ended every session; the person signs in again.
    identity.sign_in("ana@example.com", token(2), at(90)).await;
    let mut holder = identity.connect().await;
    let mut held = holder.begin().await.unwrap();
    identity.hold_the_deletion(&mut held, ana.user).await;

    // The purge holds the person and waits on the deletion; the refresh locks its session alone,
    // so it ends before the deletion is let go.
    let both = async {
        tokio::join!(identity.deletions.purge(ana.user, due(30)), async {
            identity.wait_for_a_lock().await;
            let refreshed = identity
                .sessions
                .rotate(token(2), token(3), at(120), LIFETIMES)
                .await;
            held.rollback().await.unwrap();
            refreshed
        })
    };
    let (purge, refreshed) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("neither waits without end");

    assert_eq!(rotated(refreshed).account.id, ana.user);
    assert_eq!(purge.unwrap(), ana_purged());
    assert_eq!(identity.rows_of(ana.user).await, [0; 12]);
    let after = identity
        .sessions
        .rotate(token(3), token(4), at(180), LIFETIMES)
        .await;
    assert_eq!(after.unwrap(), Refreshed::Refused);
}

#[tokio::test]
async fn the_use_cases_sign_up_refresh_accept_and_sign_out_over_postgres() {
    let identity = Identity::start().await;
    let fakes = Fakes::default();
    fakes.clock.set(at(0));
    let accounts = Arc::new(identity.accounts.clone());
    let sessions = Arc::new(identity.sessions.clone());
    let catalog = Arc::new(identity.consents.clone());
    let address = email("ana@example.com");

    RequestEmailCode {
        catalog: catalog.clone(),
        limits: fakes.limits.clone(),
        digester: fakes.digester.clone(),
        secrets: fakes.secrets.clone(),
        challenges: fakes.challenges.clone(),
        mailer: fakes.mailer.clone(),
    }
    .execute(RequestEmailCodeInput {
        email: address.clone(),
        consent: version("draft-1"),
        peer: PEER,
    })
    .await
    .unwrap();
    let signed_in = VerifyEmailCode {
        limits: fakes.limits.clone(),
        catalog: catalog.clone(),
        secrets: fakes.secrets.clone(),
        digester: fakes.digester.clone(),
        challenges: fakes.challenges.clone(),
        accounts: accounts.clone(),
        plans: fakes.plans.clone(),
        issuer: fakes.issuer.clone(),
        clock: fakes.clock.clone(),
    }
    .execute(VerifyEmailCodeInput {
        email: address.clone(),
        code: fakes.mailer.code_sent_to(&address).unwrap(),
        device_name: None,
        peer: PEER,
    })
    .await
    .unwrap();
    assert!(signed_in.new_user);
    assert!(signed_in.user.consent_current);

    let refresh = RefreshSession {
        secrets: fakes.secrets.clone(),
        digester: fakes.digester.clone(),
        sessions: sessions.clone(),
        plans: fakes.plans.clone(),
        issuer: fakes.issuer.clone(),
        events: fakes.events.clone(),
        clock: fakes.clock.clone(),
    };
    fakes.clock.set(at(60));
    let refreshed = refresh.execute(signed_in.refresh_token).await.unwrap();
    assert!(!refreshed.new_user);
    assert_eq!(refreshed.user, signed_in.user);

    identity.publish_draft_2().await;
    let get_me = GetMe {
        accounts: accounts.clone(),
        plans: fakes.plans.clone(),
        clock: fakes.clock.clone(),
    };
    assert!(
        !get_me
            .execute(signed_in.user.id)
            .await
            .unwrap()
            .consent_current
    );
    let accepted = AcceptConsent {
        catalog: catalog.clone(),
        accounts: accounts.clone(),
        plans: fakes.plans.clone(),
        clock: fakes.clock.clone(),
    }
    .execute(AcceptConsentInput {
        user: signed_in.user.id,
        consent: version("draft-2"),
    })
    .await
    .unwrap();
    assert!(accepted.consent_current);
    assert_eq!(accepted.consent_version, version("draft-2"));

    SignOut {
        digester: fakes.digester.clone(),
        sessions: sessions.clone(),
        clock: fakes.clock.clone(),
    }
    .execute(refreshed.refresh_token.clone())
    .await
    .unwrap();
    fakes.clock.set(at(120));
    let ended = refresh.execute(refreshed.refresh_token).await.unwrap_err();
    assert_eq!(ended.code(), "SESSION_ENDED");
}
