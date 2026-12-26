//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. Each keeps to its port's contract as the real adapter will: the sessions decide a
//! refresh with `rotation::decide`, the passkeys cap a user's with `passkey::check_limit`, and the
//! challenges count an attempt before they compare and an address's wrong guesses in each window.
#![allow(clippy::expect_used)] // test support: the fakes parse fixed values of their own, which cannot fail

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::{
    Clock, Entitlements, FixedClock, PersonName, PhoneNumber, Role, SessionId, UserId,
};
use thiserror::Error;
use time::{Duration, OffsetDateTime};

use crate::application::{
    AcceptConsent, CancelDeletion, CloseOtherSessions, CloseSession, FailedPurges,
    FindRetainedConsents, GetConsent, GetMe, IssueNonce, ListConsents, ListPasskeys, ListSessions,
    PurgeDueAccounts, RefreshSession, RegisterPasskey, RemovePasskey, RequestDeletion,
    RequestEmailCode, RequestEmailCodeInput, SetAccountDetails, SignInWithPasskey,
    SignInWithProvider, SignOut, StartPasskeyRegistration, StartPasskeySignIn, VerifyEmailCode,
    VerifyEmailCodeInput,
};
use crate::domain::account::Account;
use crate::domain::ceremony::{Ceremony, CeremonyId, PasskeyState};
use crate::domain::code::{Code, Guesses};
use crate::domain::consent::{AcceptedConsent, Consent, ConsentVersion};
use crate::domain::deletion::{self, PendingDeletion};
use crate::domain::device_name::DeviceName;
use crate::domain::digests::{AddressDigest, CodeDigest, NonceDigest, RetentionDigest, TokenHash};
use crate::domain::email_address::EmailAddress;
use crate::domain::errors::{Cause, IdentityError};
use crate::domain::id_token::IdToken;
use crate::domain::identity_email::{EmailKind, IdentityEmail};
use crate::domain::linking::{self, Linking};
use crate::domain::nonce::Nonce;
use crate::domain::passkey::{
    self, CredentialId, HeldPasskey, NewPasskey, PasskeyId, PasskeyOptions, PasskeyRecord,
    RegisteredPasskey, Registration, RegistrationAnswer, RegistrationContext, SignInAnswer,
    StoredPasskey,
};
use crate::domain::provider::Provider;
use crate::domain::provider_identity::ProviderIdentity;
use crate::domain::refresh_token::RefreshToken;
use crate::domain::rotation::{self, PresentedToken, RefreshState, Rotation};
use crate::domain::session::{
    Asker, LISTED_SESSIONS, LiveSession, NewSession, Revocation, Session, SessionLifetimes,
};
use crate::domain::sign_in::{ACCESS_TOKEN_LIFETIME, IssuedToken, Me, SignedIn};
use crate::ports::{
    AccessTokenIssuer, AccountStore, Attempt, CeremonyStore, CodeChallenges, ConsentCatalog,
    DeletionFact, DeletionMailer, DeletionStore, DeletionTrail, Digester, DueDeletion,
    IdTokenVerifier, IdentityMailer, NonceStore, PasskeyCheck, PasskeyStore, PasskeyVerifier,
    Plans, Purge, PurgeStore, QueuePlace, Refreshed, Requested, RetainedConsent, RetainedProof,
    RetentionDigester, Rotated, SecretSource, SecurityEvent, SecurityEvents, SessionStore,
    SignInLimits, SignedUpOrIn, UnwarnedDeletion, Warned,
};

/// The client's address of every request the fakes' helpers make.
pub const PEER: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// Takes one port of the fakes down, as a case of a test that goes over the outages.
pub type TakeDown = fn(&Fakes);

/// The credential id of 16 bytes of `byte`.
pub fn credential(byte: u8) -> CredentialId {
    CredentialId::new(vec![byte; 16]).expect("16 bytes are a credential id")
}

/// The session of a sign-in whose app names no device, `token` the hash of its first refresh token.
pub fn unnamed(token: TokenHash) -> NewSession {
    NewSession {
        token,
        device_name: None,
    }
}

/// The consent the catalog publishes first.
pub const FIRST_CONSENT: &str = "v1";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a fake's outage gives as the source of its error.
#[derive(Debug, Error)]
#[error("the fake is down")]
struct Down;

fn down() -> Cause {
    Box::new(Down)
}

/// A switch that makes a fake fail as its system would while it is down: with `Unavailable`
/// for what Postgres keeps, and with `SignInUnavailable` for what Valkey keeps and for a full
/// queue of emails.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    pub fn set(&self, down: bool) {
        self.0.store(down, Ordering::SeqCst);
    }

    fn check(&self, error: fn(Cause) -> IdentityError) -> Result<(), IdentityError> {
        if self.0.load(Ordering::SeqCst) {
            Err(error(down()))
        } else {
            Ok(())
        }
    }
}

/// The catalog, which publishes `FIRST_CONSENT` first.
#[derive(Debug)]
pub struct FakeCatalog {
    /// Every version published, each with its text: the last is the current one.
    published: Mutex<Vec<Consent>>,
    pub outage: Outage,
}

impl FakeCatalog {
    fn new(now: OffsetDateTime) -> Self {
        Self {
            published: Mutex::new(vec![consent(FIRST_CONSENT, now)]),
            outage: Outage::default(),
        }
    }

    /// Publishes a new version, which becomes the current one.
    pub fn publish(&self, version: &str, now: OffsetDateTime) {
        lock(&self.published).push(consent(version, now));
    }

    fn last(&self) -> Consent {
        let published = lock(&self.published);
        published
            .last()
            .expect("the catalog publishes its first consent as it is made")
            .clone()
    }
}

fn consent(version: &str, published_at: OffsetDateTime) -> Consent {
    Consent {
        version: ConsentVersion::parse(version).expect("a fake's consent version is valid"),
        text: format!("El consentimiento {version}."),
        published_at,
    }
}

#[async_trait]
impl ConsentCatalog for FakeCatalog {
    async fn current(&self) -> Result<Consent, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        Ok(self.last())
    }
}

#[derive(Debug, Clone)]
struct AccountRow {
    email: EmailAddress,
    created_at: OffsetDateTime,
    name: Option<PersonName>,
    phone: Option<PhoneNumber>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenRow {
    Live,
    Replaced { at: OffsetDateTime, by: TokenHash },
    Retired,
}

#[derive(Debug)]
struct PasskeyRow {
    stored: StoredPasskey,
    device_name: Option<DeviceName>,
    created_at: OffsetDateTime,
    last_used_at: Option<OffsetDateTime>,
}

#[derive(Debug, Default)]
struct Rows {
    accounts: HashMap<UserId, AccountRow>,
    /// When each user first accepted each version of the consent.
    acceptances: HashMap<(UserId, ConsentVersion), OffsetDateTime>,
    /// The user of each provider's subject.
    identities: HashMap<(Provider, String), UserId>,
    sessions: HashMap<SessionId, Session>,
    /// Why each revoked session was revoked: its first reason, as the real store keeps it.
    revocations: HashMap<SessionId, Revocation>,
    /// The names of the sessions' devices; a session without one has no entry.
    device_names: HashMap<SessionId, DeviceName>,
    tokens: HashMap<TokenHash, (SessionId, TokenRow)>,
    /// The passkeys, by their credential ids, which no two share.
    passkeys: HashMap<CredentialId, PasskeyRow>,
    /// Each person's pending deletion, with the digest of the address it was asked under.
    deletions: HashMap<UserId, (PendingDeletion, RetentionDigest)>,
    /// The proofs of the completed deletions, each under the digest of its address.
    retained: Vec<(RetentionDigest, RetainedProof)>,
}

impl Rows {
    fn user_of(&self, email: &EmailAddress) -> Option<UserId> {
        self.accounts
            .iter()
            .find(|(_, row)| row.email == *email)
            .map(|(id, _)| *id)
    }

    fn create(&mut self, email: EmailAddress, now: OffsetDateTime) -> UserId {
        let id = UserId::generate();
        self.accounts.insert(
            id,
            AccountRow {
                email,
                created_at: now,
                name: None,
                phone: None,
            },
        );
        id
    }

    /// Records that `user`, when they exist, accepted `consent`. A version accepted already keeps the time of its first
    /// acceptance, as the real one does.
    fn accept(&mut self, user: UserId, consent: &ConsentVersion, now: OffsetDateTime) {
        if self.accounts.contains_key(&user) {
            self.acceptances
                .entry((user, consent.clone()))
                .or_insert(now);
        }
    }

    fn start(&mut self, user: UserId, new: NewSession, now: OffsetDateTime) -> SessionId {
        let id = SessionId::generate();
        let session = Session {
            id,
            user,
            created_at: now,
            last_used_at: now,
            revoked: false,
        };
        self.sessions.insert(id, session);
        self.tokens.insert(new.token, (id, TokenRow::Live));
        if let Some(name) = new.device_name {
            self.device_names.insert(id, name);
        }
        id
    }

    /// Holds `passkey` for `user` unless the limit or its credential id refuses it.
    fn hold(
        &mut self,
        user: UserId,
        passkey: &NewPasskey,
        device_name: Option<&DeviceName>,
        now: OffsetDateTime,
    ) -> Result<RegisteredPasskey, IdentityError> {
        let rows = self.passkeys.values();
        let held = rows.filter(|row| row.stored.user == user);
        passkey::check_limit(held.count())?;
        if self.passkeys.contains_key(&passkey.credential_id) {
            return Err(IdentityError::PasskeyAlreadyRegistered);
        }
        let id = PasskeyId::generate();
        let row = PasskeyRow {
            stored: StoredPasskey {
                id,
                user,
                record: passkey.record.clone(),
            },
            device_name: device_name.cloned(),
            created_at: now,
            last_used_at: None,
        };
        self.passkeys.insert(passkey.credential_id.clone(), row);
        Ok(RegisteredPasskey {
            id,
            created_at: now,
        })
    }

    /// The presented token as `rotation::decide` reads it: a replaced token's successor is
    /// unused while it is live.
    fn presented(&self, row: TokenRow) -> PresentedToken {
        match row {
            TokenRow::Live => PresentedToken::Live,
            TokenRow::Replaced { at, by } => PresentedToken::Replaced {
                at,
                successor_unused: self.tokens.get(&by).map(|(_, row)| *row) == Some(TokenRow::Live),
            },
            TokenRow::Retired => PresentedToken::Retired,
        }
    }

    fn revoke(&mut self, id: SessionId, revocation: Revocation) {
        if let Some(session) = self.sessions.get_mut(&id) {
            session.revoked = true;
            self.revocations.entry(id).or_insert(revocation);
        }
    }

    /// The sessions of `user` live at `now`.
    fn live_of(
        &self,
        user: UserId,
        lifetimes: SessionLifetimes,
        now: OffsetDateTime,
    ) -> Vec<&Session> {
        self.sessions
            .values()
            .filter(|session| session.is_live_of(user, lifetimes, now))
            .collect()
    }

    /// Whether `id` is a live session of `user` at `now`.
    fn is_live_of(
        &self,
        id: SessionId,
        user: UserId,
        lifetimes: SessionLifetimes,
        now: OffsetDateTime,
    ) -> bool {
        self.sessions
            .get(&id)
            .is_some_and(|session| session.is_live_of(user, lifetimes, now))
    }

    /// Deletes `user` and every row that cascades from them, and keeps the consents they accepted
    /// under `digest`, as the purge's transaction does.
    fn purge(&mut self, user: UserId, digest: RetentionDigest, now: OffsetDateTime) {
        let mut consents: Vec<RetainedConsent> = self
            .acceptances
            .iter()
            .filter(|((owner, _), _)| *owner == user)
            .map(|((_, version), accepted_at)| RetainedConsent {
                version: version.clone(),
                accepted_at: *accepted_at,
            })
            .collect();
        consents.sort_by_key(|consent| consent.accepted_at);
        let proof = RetainedProof {
            deleted_at: now,
            consents,
        };
        self.retained.push((digest, proof));
        self.acceptances.retain(|(owner, _), _| *owner != user);
        self.accounts.remove(&user);
        self.deletions.remove(&user);
        self.identities.retain(|_, owner| *owner != user);
        let sessions: HashSet<SessionId> = self
            .sessions
            .values()
            .filter(|session| session.user == user)
            .map(|session| session.id)
            .collect();
        self.sessions.retain(|id, _| !sessions.contains(id));
        self.revocations.retain(|id, _| !sessions.contains(id));
        self.device_names.retain(|id, _| !sessions.contains(id));
        self.tokens
            .retain(|_, (session, _)| !sessions.contains(session));
        self.passkeys.retain(|_, row| row.stored.user != user);
    }
}

/// The cause of a job's write that a test made fail, which names its user, so that a test tells
/// which write an error came from.
#[derive(Debug, Error)]
#[error("the fake failed a write")]
pub struct FailedWrite(pub UserId);

/// What a test makes the job meet when it comes to write about a user.
#[derive(Debug, Default)]
struct JobScript {
    /// Users whose next write fails, as a transaction that fails does.
    failing: HashSet<UserId>,
    /// Users someone else holds, whom a purge passes over.
    held: HashSet<UserId>,
    /// The deletion each user is to have once the job has read it: `None` takes it away.
    meanwhile: HashMap<UserId, Option<PendingDeletion>>,
}

impl JobScript {
    /// The start of a write about `user`: the change made meanwhile, if any, then the failure.
    fn begin(&mut self, rows: &mut Rows, user: UserId) -> Result<(), IdentityError> {
        match self.meanwhile.remove(&user) {
            Some(Some(changed)) => {
                rows.deletions
                    .entry(user)
                    .and_modify(|(pending, _)| *pending = changed);
            }
            Some(None) => {
                rows.deletions.remove(&user);
            }
            None => {}
        }
        if self.failing.remove(&user) {
            return Err(IdentityError::Unavailable(Box::new(FailedWrite(user))));
        }
        Ok(())
    }
}

/// The page of `rows` after `after` in the order of `key`, at most `limit` long.
fn page<T>(
    mut rows: Vec<T>,
    key: impl Fn(&T) -> (OffsetDateTime, UserId),
    after: Option<(OffsetDateTime, UserId)>,
    limit: u16,
) -> Vec<T> {
    rows.retain(|row| after.is_none_or(|after| key(row) > after));
    rows.sort_by_key(&key);
    rows.truncate(usize::from(limit));
    rows
}

/// The accounts, their providers' identities, the sessions and their chains of refresh tokens, and
/// the passkeys, in one store as they are in Postgres: each step holds the one lock, as the real
/// one is one transaction, and an outage fails them all; `passkey_outage` fails the passkeys alone,
/// `deletion_outage` the deletions, and `due_outage` the job's pages of due deletions alone. The
/// job's writes meet what a test scripts for a user: a failure, a hold, or a change made since the
/// job read the deletion, as while its email was leaving.
/// A sign-in with a provider decides with `linking::decide`, as the real one does. `consent_current`
/// is read against the catalog, as the SQL reads it.
#[derive(Debug)]
pub struct FakeDatabase {
    catalog: Arc<FakeCatalog>,
    rows: Mutex<Rows>,
    pub outage: Outage,
    pub passkey_outage: Outage,
    pub deletion_outage: Outage,
    pub due_outage: Outage,
    script: Mutex<JobScript>,
}

impl FakeDatabase {
    /// Makes the job's next write about `user` fail, as a transaction that fails does.
    pub fn fail_next_write_of(&self, user: UserId) {
        lock(&self.script).failing.insert(user);
    }

    /// Holds `user` as another transaction would, so that a purge passes them over.
    pub fn hold_person(&self, user: UserId) {
        lock(&self.script).held.insert(user);
    }

    /// Gives `user` the deletion `changed`, or takes theirs away when it is `None`, as the job's
    /// next write about them begins: as if someone had changed it since the job read it.
    pub fn change_meanwhile(&self, user: UserId, changed: Option<PendingDeletion>) {
        lock(&self.script).meanwhile.insert(user, changed);
    }

    /// The deletion pending for `user`, and the digest of the address it was asked under.
    pub fn pending_deletion(&self, user: UserId) -> Option<(PendingDeletion, RetentionDigest)> {
        lock(&self.rows).deletions.get(&user).copied()
    }

    /// Marks the deletion pending for `user` warned at `at`, as the job does once its email left.
    pub fn warn_deletion(&self, user: UserId, at: OffsetDateTime) {
        let mut rows = lock(&self.rows);
        let (pending, _) = rows.deletions.get_mut(&user).expect("a deletion pending");
        pending.warned_at = Some(at);
    }

    /// Keeps `proof` under `digest`, as the job leaves an account it deleted.
    pub fn retain(&self, digest: RetentionDigest, proof: RetainedProof) {
        lock(&self.rows).retained.push((digest, proof));
    }

    fn deletions_up(&self) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        self.deletion_outage.check(IdentityError::Unavailable)
    }

    /// How many sessions `user` has started, revoked or not.
    pub fn sessions_of(&self, user: UserId) -> usize {
        lock(&self.rows)
            .sessions
            .values()
            .filter(|session| session.user == user)
            .count()
    }

    /// Why each revoked session of `user` was revoked, the oldest session first.
    pub fn revocations_of(&self, user: UserId) -> Vec<Revocation> {
        let rows = lock(&self.rows);
        let mut revoked: Vec<(SessionId, Revocation)> = rows
            .sessions
            .values()
            .filter(|session| session.user == user)
            .filter_map(|session| Some((session.id, *rows.revocations.get(&session.id)?)))
            .collect();
        revoked.sort_by_key(|(id, _)| *id);
        revoked
            .into_iter()
            .map(|(_, revocation)| revocation)
            .collect()
    }

    /// The device's name of each session `user` has started, the oldest session first.
    pub fn device_names_of(&self, user: UserId) -> Vec<Option<DeviceName>> {
        let rows = lock(&self.rows);
        let mut sessions: Vec<SessionId> = rows
            .sessions
            .values()
            .filter(|session| session.user == user)
            .map(|session| session.id)
            .collect();
        sessions.sort();
        sessions
            .iter()
            .map(|id| rows.device_names.get(id).cloned())
            .collect()
    }

    fn passkeys_up(&self) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        self.passkey_outage.check(IdentityError::Unavailable)
    }

    /// The consents `user` accepted, in the order they were published.
    fn accepted(&self, rows: &Rows, user: UserId) -> Vec<AcceptedConsent> {
        let published = lock(&self.catalog.published);
        published
            .iter()
            .filter_map(|consent| {
                let accepted_at = *rows.acceptances.get(&(user, consent.version.clone()))?;
                Some(AcceptedConsent {
                    version: consent.version.clone(),
                    text: consent.text.clone(),
                    accepted_at,
                    current: Some(consent) == published.last(),
                })
            })
            .collect()
    }

    /// The account of `id`, which has accepted a consent: one that has not is a damaged row, as
    /// it is for the real one.
    fn account(&self, rows: &Rows, id: UserId) -> Result<Account, IdentityError> {
        let newest = self.accepted(rows, id).pop();
        let (row, consent) = rows
            .accounts
            .get(&id)
            .zip(newest)
            .ok_or_else(|| IdentityError::Unavailable(down()))?;
        Ok(Account {
            id,
            email: row.email.clone(),
            role: Role::Trader,
            consent_version: consent.version,
            consent_current: consent.current,
            created_at: row.created_at,
            name: row.name.clone(),
            phone: row.phone.clone(),
            deletion_due_at: rows.deletions.get(&id).map(|(pending, _)| pending.due_at),
        })
    }

    /// The end of a sign-in's step: the user's acceptance of `consent`, and a session.
    fn signed(
        &self,
        rows: &mut Rows,
        (id, new_user): (UserId, bool),
        consent: &ConsentVersion,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        rows.accept(id, consent, now);
        let session = rows.start(id, session, now);
        Ok(SignedUpOrIn {
            account: self.account(rows, id)?,
            new_user,
            session,
        })
    }
}

#[async_trait]
impl AccountStore for FakeDatabase {
    async fn sign_up_or_in(
        &self,
        email: &EmailAddress,
        consent: &ConsentVersion,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        let user = match rows.user_of(email) {
            Some(found) => (found, false),
            None => (rows.create(email.clone(), now), true),
        };
        self.signed(&mut rows, user, consent, session, now)
    }

    async fn sign_in_with_provider(
        &self,
        identity: &ProviderIdentity,
        consent: &ConsentVersion,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        let key = (identity.provider, identity.subject.clone());
        let email = identity.linkable_email();
        let by_email = email.as_ref().and_then(|email| rows.user_of(email));
        let user = match linking::decide(rows.identities.get(&key).copied(), email, by_email) {
            Linking::SignIn(user) => (user, false),
            Linking::Link(user, _) => {
                rows.identities.insert(key, user);
                (user, false)
            }
            Linking::Create(email) => {
                let user = rows.create(email, now);
                rows.identities.insert(key, user);
                (user, true)
            }
            Linking::Refuse => return Err(IdentityError::EmailNotVerified),
        };
        self.signed(&mut rows, user, consent, session, now)
    }

    async fn me(&self, user: UserId) -> Result<Account, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let rows = lock(&self.rows);
        if !rows.accounts.contains_key(&user) {
            return Err(IdentityError::SessionEnded);
        }
        self.account(&rows, user)
    }

    async fn set_details(
        &self,
        user: UserId,
        name: &PersonName,
        phone: Option<&PhoneNumber>,
    ) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        let row = rows
            .accounts
            .get_mut(&user)
            .ok_or_else(|| IdentityError::Unavailable(down()))?;
        row.name = Some(name.clone());
        row.phone = phone.cloned();
        Ok(())
    }

    async fn accept(
        &self,
        user: UserId,
        consent: &ConsentVersion,
        now: OffsetDateTime,
    ) -> Result<Account, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        rows.accept(user, consent, now);
        self.account(&rows, user)
    }

    async fn consents(&self, user: UserId) -> Result<Vec<AcceptedConsent>, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut consents = self.accepted(&lock(&self.rows), user);
        consents.sort_by(|one, other| {
            let newest_first = other.accepted_at.cmp(&one.accepted_at);
            newest_first.then_with(|| one.version.as_str().cmp(other.version.as_str()))
        });
        Ok(consents)
    }
}

#[async_trait]
impl PasskeyStore for FakeDatabase {
    async fn registration_context(
        &self,
        user: UserId,
    ) -> Result<RegistrationContext, IdentityError> {
        self.passkeys_up()?;
        let rows = lock(&self.rows);
        Ok(RegistrationContext {
            email: self.account(&rows, user)?.email,
            credentials: rows
                .passkeys
                .iter()
                .filter(|(_, row)| row.stored.user == user)
                .map(|(credential, _)| credential.clone())
                .collect(),
        })
    }

    async fn find(
        &self,
        credential: &CredentialId,
    ) -> Result<Option<StoredPasskey>, IdentityError> {
        self.passkeys_up()?;
        let rows = lock(&self.rows);
        Ok(rows.passkeys.get(credential).map(|row| row.stored.clone()))
    }

    async fn held(&self, user: UserId) -> Result<Vec<HeldPasskey>, IdentityError> {
        self.passkeys_up()?;
        let rows = lock(&self.rows);
        let mut held: Vec<HeldPasskey> = rows
            .passkeys
            .values()
            .filter(|row| row.stored.user == user)
            .map(|row| HeldPasskey {
                id: row.stored.id,
                device_name: row.device_name.clone(),
                created_at: row.created_at,
                last_used_at: row.last_used_at,
            })
            .collect();
        held.sort_by_key(|passkey| (passkey.created_at, passkey.id));
        Ok(held)
    }

    async fn register(
        &self,
        asker: Asker,
        passkey: &NewPasskey,
        device_name: Option<&DeviceName>,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Registration, IdentityError> {
        self.passkeys_up()?;
        let mut rows = lock(&self.rows);
        if !rows.is_live_of(asker.session, asker.user, lifetimes, now) {
            return Err(IdentityError::SessionEnded);
        }
        let passkey = rows.hold(asker.user, passkey, device_name, now)?;
        Ok(Registration {
            passkey,
            email: self.account(&rows, asker.user)?.email,
        })
    }

    async fn remove(
        &self,
        asker: Asker,
        passkey: PasskeyId,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<(), IdentityError> {
        self.passkeys_up()?;
        let mut rows = lock(&self.rows);
        if !rows.is_live_of(asker.session, asker.user, lifetimes, now) {
            return Err(IdentityError::SessionEnded);
        }
        let held = rows.passkeys.len();
        rows.passkeys
            .retain(|_, row| (row.stored.user, row.stored.id) != (asker.user, passkey));
        if rows.passkeys.len() == held {
            return Err(IdentityError::PasskeyNotFound);
        }
        Ok(())
    }

    async fn sign_in(
        &self,
        passkey: &StoredPasskey,
        record: Option<&PasskeyRecord>,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        self.passkeys_up()?;
        let mut rows = lock(&self.rows);
        let held = rows
            .passkeys
            .values_mut()
            .find(|row| row.stored == *passkey)
            .ok_or(IdentityError::PasskeyInvalid)?;
        if let Some(record) = record {
            held.stored.record = record.clone();
        }
        held.last_used_at = Some(now);
        let session = rows.start(passkey.user, session, now);
        Ok(SignedUpOrIn {
            account: self.account(&rows, passkey.user)?,
            new_user: false,
            session,
        })
    }
}

#[async_trait]
impl SessionStore for FakeDatabase {
    async fn rotate(
        &self,
        presented: TokenHash,
        replacement: TokenHash,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Refreshed, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        let Some(&(id, row)) = rows.tokens.get(&presented) else {
            return Ok(Refreshed::Refused);
        };
        let session = rows
            .sessions
            .get(&id)
            .cloned()
            .expect("a token's session is kept");
        let state = RefreshState {
            token: rows.presented(row),
            session,
        };
        match (rotation::decide(&state, lifetimes, now), row) {
            (Rotation::Rotate, _) => {
                let replaced = TokenRow::Replaced {
                    at: now,
                    by: replacement,
                };
                rows.tokens.insert(presented, (id, replaced));
            }
            (Rotation::RotateAgain, TokenRow::Replaced { by, .. }) => {
                rows.tokens.insert(by, (id, TokenRow::Retired));
            }
            (Rotation::Revoke(revocation), _) => {
                rows.revoke(id, revocation);
                return Ok(Refreshed::Reused(id));
            }
            _ => return Ok(Refreshed::Refused),
        }
        rows.tokens.insert(replacement, (id, TokenRow::Live));
        rows.sessions
            .entry(id)
            .and_modify(|session| session.last_used_at = now);
        Ok(Refreshed::Rotated(Rotated {
            session: id,
            created_at: state.session.created_at,
            account: self.account(&rows, state.session.user)?,
        }))
    }

    async fn end(&self, token: TokenHash, _now: OffsetDateTime) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        if let Some(&(id, _)) = rows.tokens.get(&token) {
            rows.revoke(id, Revocation::SignedOut);
        }
        Ok(())
    }

    async fn live(
        &self,
        user: UserId,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Vec<LiveSession>, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let rows = lock(&self.rows);
        let mut live: Vec<LiveSession> = rows
            .live_of(user, lifetimes, now)
            .into_iter()
            .map(|session| LiveSession {
                id: session.id,
                device_name: rows.device_names.get(&session.id).cloned(),
                created_at: session.created_at,
                last_used_at: session.last_used_at,
            })
            .collect();
        live.sort_by_key(|session| (Reverse(session.last_used_at), session.id));
        live.truncate(LISTED_SESSIONS);
        Ok(live)
    }

    async fn close(
        &self,
        asker: Asker,
        session: SessionId,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        if !rows.is_live_of(asker.session, asker.user, lifetimes, now) {
            return Err(IdentityError::SessionEnded);
        }
        if !rows.is_live_of(session, asker.user, lifetimes, now) {
            return Err(IdentityError::SessionNotFound);
        }
        rows.revoke(session, Revocation::Closed);
        Ok(())
    }

    async fn close_others(
        &self,
        asker: Asker,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<u64, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        if !rows.is_live_of(asker.session, asker.user, lifetimes, now) {
            return Err(IdentityError::SessionEnded);
        }
        let others: Vec<SessionId> = rows
            .live_of(asker.user, lifetimes, now)
            .into_iter()
            .map(|session| session.id)
            .filter(|id| *id != asker.session)
            .collect();
        for id in &others {
            rows.revoke(*id, Revocation::Closed);
        }
        Ok(others.len() as u64)
    }
}

#[async_trait]
impl DeletionStore for FakeDatabase {
    async fn request(
        &self,
        asker: Asker,
        digest: RetentionDigest,
        due_at: OffsetDateTime,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Requested, IdentityError> {
        self.deletions_up()?;
        let mut rows = lock(&self.rows);
        if !rows.is_live_of(asker.session, asker.user, lifetimes, now) {
            return Err(IdentityError::SessionEnded);
        }
        let pending = rows.deletions.get(&asker.user).map(|(pending, _)| *pending);
        let requested = deletion::request(pending, due_at, now);
        rows.deletions.insert(asker.user, (requested, digest));
        // Every live session ends, the asker's own included.
        let live: Vec<SessionId> = rows
            .live_of(asker.user, lifetimes, now)
            .into_iter()
            .map(|session| session.id)
            .collect();
        for id in live {
            rows.revoke(id, Revocation::AccountDeletion);
        }
        let apple_linked = rows
            .identities
            .iter()
            .any(|((provider, _), user)| *provider == Provider::Apple && *user == asker.user);
        Ok(Requested {
            due_at: requested.due_at,
            apple_linked,
        })
    }

    async fn cancel(
        &self,
        asker: Asker,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<bool, IdentityError> {
        self.deletions_up()?;
        let mut rows = lock(&self.rows);
        if !rows.is_live_of(asker.session, asker.user, lifetimes, now) {
            return Err(IdentityError::SessionEnded);
        }
        Ok(rows.deletions.remove(&asker.user).is_some())
    }

    async fn retained(
        &self,
        digest: &RetentionDigest,
    ) -> Result<Vec<RetainedProof>, IdentityError> {
        self.deletions_up()?;
        let rows = lock(&self.rows);
        let mut proofs: Vec<RetainedProof> = rows
            .retained
            .iter()
            .filter(|(kept, _)| kept == digest)
            .map(|(_, proof)| proof.clone())
            .collect();
        proofs.sort_by_key(|proof| proof.deleted_at);
        Ok(proofs)
    }
}

#[async_trait]
impl PurgeStore for FakeDatabase {
    async fn unwarned(
        &self,
        after: Option<(OffsetDateTime, UserId)>,
        limit: u16,
    ) -> Result<Vec<UnwarnedDeletion>, IdentityError> {
        self.deletions_up()?;
        let rows = lock(&self.rows);
        let unwarned = rows
            .deletions
            .iter()
            .filter(|(_, (pending, _))| pending.warned_at.is_none())
            .filter_map(|(user, (pending, _))| {
                Some(UnwarnedDeletion {
                    user: *user,
                    address: rows.accounts.get(user)?.email.clone(),
                    requested_at: pending.requested_at,
                    due_at: pending.due_at,
                })
            })
            .collect();
        let key = |deletion: &UnwarnedDeletion| (deletion.requested_at, deletion.user);
        Ok(page(unwarned, key, after, limit))
    }

    async fn mark_warned(&self, warned: Warned) -> Result<bool, IdentityError> {
        self.deletions_up()?;
        let mut rows = lock(&self.rows);
        lock(&self.script).begin(&mut rows, warned.user)?;
        let read = rows
            .deletions
            .get_mut(&warned.user)
            .map(|(pending, _)| pending)
            .filter(|pending| {
                pending.requested_at == warned.requested_at && pending.due_at == warned.due_at
            });
        let Some(pending) = read else {
            return Ok(false);
        };
        pending.warned_at = Some(warned.at);
        pending.due_at = warned.new_due_at;
        Ok(true)
    }

    async fn due(
        &self,
        now: OffsetDateTime,
        after: Option<(OffsetDateTime, UserId)>,
        limit: u16,
    ) -> Result<Vec<DueDeletion>, IdentityError> {
        self.deletions_up()?;
        self.due_outage.check(IdentityError::Unavailable)?;
        let rows = lock(&self.rows);
        let due = rows
            .deletions
            .iter()
            .filter(|(_, (pending, _))| deletion::may_go(pending, now))
            .map(|(user, (pending, _))| DueDeletion {
                user: *user,
                due_at: pending.due_at,
                warned: pending.warned_at.is_some(),
            })
            .collect();
        let key = |deletion: &DueDeletion| (deletion.due_at, deletion.user);
        Ok(page(due, key, after, limit))
    }

    async fn purge(&self, user: UserId, now: OffsetDateTime) -> Result<Purge, IdentityError> {
        self.deletions_up()?;
        let mut rows = lock(&self.rows);
        let mut script = lock(&self.script);
        script.begin(&mut rows, user)?;
        if script.held.contains(&user) {
            return Ok(Purge::Passed);
        }
        let Some(account) = rows.accounts.get(&user).cloned() else {
            return Ok(Purge::Passed);
        };
        let Some((pending, digest)) = rows.deletions.get(&user).copied() else {
            return Ok(Purge::NotDue);
        };
        if !deletion::may_go(&pending, now) {
            return Ok(Purge::NotDue);
        }
        rows.purge(user, digest, now);
        Ok(Purge::Deleted {
            address: account.email,
            warned: pending.warned_at.is_some(),
        })
    }
}

#[derive(Debug, Clone)]
struct Challenge {
    code: CodeDigest,
    consent: ConsentVersion,
    attempts: u32,
    expires_at: OffsetDateTime,
}

#[derive(Debug, Default)]
struct ChallengeRows {
    challenges: HashMap<AddressDigest, Challenge>,
    /// The wrong guesses of each address, by the number of their window.
    wrong: HashMap<(AddressDigest, i128), u32>,
}

/// The number of the window `now` falls in, its windows counted from the Unix epoch, and the
/// time left of it.
fn window(now: OffsetDateTime, length: Duration) -> (i128, std::time::Duration) {
    let elapsed = (now - OffsetDateTime::UNIX_EPOCH).whole_milliseconds();
    let length = length.whole_milliseconds();
    let number = elapsed.div_euclid(length);
    let left = u64::try_from((number + 1) * length - elapsed).expect("a window is short");
    (number, std::time::Duration::from_millis(left))
}

/// The challenges, which expire on the clock they are given.
#[derive(Debug)]
pub struct FakeChallenges {
    clock: Arc<FixedClock>,
    rows: Mutex<ChallengeRows>,
    pub outage: Outage,
}

#[async_trait]
impl CodeChallenges for FakeChallenges {
    async fn store(
        &self,
        address: AddressDigest,
        code: CodeDigest,
        consent: ConsentVersion,
        lifetime: Duration,
    ) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        let challenge = Challenge {
            code,
            consent,
            attempts: 0,
            expires_at: self.clock.now() + lifetime,
        };
        lock(&self.rows).challenges.insert(address, challenge);
        Ok(())
    }

    async fn attempt(
        &self,
        address: AddressDigest,
        code: CodeDigest,
        guesses: Guesses,
    ) -> Result<Attempt, IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        let now = self.clock.now();
        let mut rows = lock(&self.rows);
        let ChallengeRows { challenges, wrong } = &mut *rows;
        challenges.retain(|_, challenge| challenge.expires_at > now);
        let Some(challenge) = challenges.get_mut(&address) else {
            return Ok(Attempt::NoChallenge);
        };
        let (number, retry_after) = window(now, guesses.window);
        let wrong_guesses = wrong.entry((address, number)).or_default();
        if *wrong_guesses >= guesses.wrong_per_window {
            return Ok(Attempt::Locked { retry_after });
        }
        challenge.attempts += 1;
        let attempts_left = guesses.per_code.saturating_sub(challenge.attempts);
        let answer = if challenge.code == code {
            Attempt::Signed(challenge.consent.clone())
        } else {
            *wrong_guesses += 1;
            Attempt::Wrong { attempts_left }
        };
        if matches!(answer, Attempt::Signed(_)) || attempts_left == 0 {
            challenges.remove(&address);
        }
        Ok(answer)
    }
}

/// A limit the fake can be told to refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    CodeRequestsFrom(IpAddr),
    CodeRequestsFor(AddressDigest),
    VerifiesFrom(IpAddr),
    SignInsFrom(IpAddr),
}

/// The limits, which refuse only what they are told to.
#[derive(Debug, Default)]
pub struct FakeLimits {
    refused: Mutex<Vec<(Limit, std::time::Duration)>>,
    pub outage: Outage,
}

impl FakeLimits {
    pub fn refuse(&self, limit: Limit, retry_after: std::time::Duration) {
        lock(&self.refused).push((limit, retry_after));
    }

    fn check(&self, limits: &[Limit]) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        match lock(&self.refused)
            .iter()
            .find(|(limit, _)| limits.contains(limit))
        {
            Some(&(_, retry_after)) => Err(IdentityError::RateLimited { retry_after }),
            None => Ok(()),
        }
    }
}

#[async_trait]
impl SignInLimits for FakeLimits {
    async fn code_request(
        &self,
        peer: IpAddr,
        address: &AddressDigest,
    ) -> Result<(), IdentityError> {
        self.check(&[
            Limit::CodeRequestsFrom(peer),
            Limit::CodeRequestsFor(*address),
        ])
    }

    async fn verify(&self, peer: IpAddr) -> Result<(), IdentityError> {
        self.check(&[Limit::VerifiesFrom(peer)])
    }

    async fn sign_in(&self, peer: IpAddr) -> Result<(), IdentityError> {
        self.check(&[Limit::SignInsFrom(peer)])
    }
}

/// The secrets, from a counter: every code, token and nonce differs from the one before. An
/// outage fails every draw with `Unavailable`, as the system's random source failing does.
#[derive(Debug, Default)]
pub struct FakeSecrets {
    drawn: AtomicU64,
    pub outage: Outage,
}

impl FakeSecrets {
    fn next(&self) -> Result<u64, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        Ok(self.drawn.fetch_add(1, Ordering::SeqCst))
    }
}

impl SecretSource for FakeSecrets {
    fn code(&self) -> Result<Code, IdentityError> {
        Ok(
            Code::parse(&format!("{:06}", self.next()? % 1_000_000))
                .expect("six digits are a code"),
        )
    }

    fn refresh_token(&self) -> Result<RefreshToken, IdentityError> {
        Ok(RefreshToken::parse(&format!("{:043}", self.next()?))
            .expect("43 digits are a refresh token"))
    }

    fn nonce(&self) -> Result<Nonce, IdentityError> {
        Ok(Nonce::parse(&format!("{:043}", self.next()?)).expect("43 digits are a nonce"))
    }

    fn ceremony(&self) -> Result<CeremonyId, IdentityError> {
        Ok(CeremonyId::parse(&format!("{:043}", self.next()?))
            .expect("43 digits are a ceremony id"))
    }
}

/// The digests, from SipHash: stable within a build, and not a secret's.
#[derive(Debug, Default)]
pub struct FakeDigester;

fn digest(parts: &[&[u8]]) -> [u8; 32] {
    let mut bytes = [0; 32];
    for (index, chunk) in bytes.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let mut hasher = DefaultHasher::new();
        index.hash(&mut hasher);
        parts.hash(&mut hasher);
        chunk.copy_from_slice(&hasher.finish().to_be_bytes());
    }
    bytes
}

impl Digester for FakeDigester {
    fn address(&self, address: &EmailAddress) -> AddressDigest {
        AddressDigest::from_bytes(digest(&[b"address", address.as_str().as_bytes()]))
    }

    fn code(&self, address: &AddressDigest, code: &Code) -> CodeDigest {
        CodeDigest::from_bytes(digest(&[
            b"code",
            address.as_bytes(),
            code.as_str().as_bytes(),
        ]))
    }

    fn token(&self, token: &RefreshToken) -> TokenHash {
        TokenHash::from_bytes(digest(&[b"token", token.as_str().as_bytes()]))
    }

    fn nonce(&self, nonce: &Nonce) -> NonceDigest {
        NonceDigest::from_bytes(digest(&[b"nonce", nonce.as_str().as_bytes()]))
    }
}

/// The retention digests, from SipHash under a key of the fake's own, so that a test can digest
/// an address under another key and find nothing there.
#[derive(Debug, Default)]
pub struct FakeRetentionDigester {
    key: u8,
}

impl FakeRetentionDigester {
    pub const fn new(key: u8) -> Self {
        Self { key }
    }
}

impl RetentionDigester for FakeRetentionDigester {
    fn address(&self, address: &EmailAddress) -> RetentionDigest {
        RetentionDigest::from_bytes(digest(&[
            b"retention",
            &[self.key],
            address.as_str().as_bytes(),
        ]))
    }
}

/// The nonces, each held until the clock reaches its expiry, and spent once.
#[derive(Debug)]
pub struct FakeNonces {
    clock: Arc<FixedClock>,
    expiries: Mutex<HashMap<NonceDigest, OffsetDateTime>>,
    pub outage: Outage,
}

impl FakeNonces {
    /// Whether `nonce` is held and has not expired.
    pub fn holds(&self, nonce: &NonceDigest) -> bool {
        lock(&self.expiries)
            .get(nonce)
            .is_some_and(|&expiry| self.clock.now() < expiry)
    }

    /// How many nonces are held and have not expired.
    pub fn held(&self) -> usize {
        let now = self.clock.now();
        lock(&self.expiries)
            .values()
            .filter(|&&expiry| now < expiry)
            .count()
    }
}

#[async_trait]
impl NonceStore for FakeNonces {
    async fn store(&self, nonce: &NonceDigest, lifetime: Duration) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        let now = self.clock.now();
        let mut expiries = lock(&self.expiries);
        if expiries.get(nonce).is_some_and(|&expiry| now < expiry) {
            return Err(IdentityError::SignInUnavailable(
                "a nonce drawn is held already".into(),
            ));
        }
        expiries.insert(*nonce, now + lifetime);
        Ok(())
    }

    async fn consume(&self, nonce: &NonceDigest) -> Result<bool, IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        let expiry = lock(&self.expiries).remove(nonce);
        Ok(expiry.is_some_and(|expiry| self.clock.now() < expiry))
    }
}

/// The ceremonies, each held until the clock reaches its expiry, and taken once.
#[derive(Debug)]
pub struct FakeCeremonies {
    clock: Arc<FixedClock>,
    held: Mutex<HashMap<CeremonyId, (Ceremony, OffsetDateTime)>>,
    pub outage: Outage,
}

impl FakeCeremonies {
    /// The ceremony held under `id`, unless it has expired; looking spends nothing.
    pub fn holding(&self, id: &CeremonyId) -> Option<Ceremony> {
        let now = self.clock.now();
        lock(&self.held)
            .get(id)
            .filter(|&&(_, expiry)| now < expiry)
            .map(|(ceremony, _)| ceremony.clone())
    }

    /// How many ceremonies are held and have not expired.
    pub fn held(&self) -> usize {
        let now = self.clock.now();
        lock(&self.held)
            .values()
            .filter(|&&(_, expiry)| now < expiry)
            .count()
    }
}

#[async_trait]
impl CeremonyStore for FakeCeremonies {
    async fn store(
        &self,
        id: &CeremonyId,
        ceremony: &Ceremony,
        lifetime: Duration,
    ) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        let now = self.clock.now();
        let mut held = lock(&self.held);
        if held.get(id).is_some_and(|&(_, expiry)| now < expiry) {
            return Err(IdentityError::SignInUnavailable(
                "a ceremony id drawn is held already".into(),
            ));
        }
        held.insert(id.clone(), (ceremony.clone(), now + lifetime));
        Ok(())
    }

    async fn take(&self, id: &CeremonyId) -> Result<Option<Ceremony>, IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        let taken = lock(&self.held).remove(id);
        let now = self.clock.now();
        Ok(taken.and_then(|(ceremony, expiry)| (now < expiry).then_some(ceremony)))
    }
}

/// The trail of the deletions: the facts it was told, in their order.
#[derive(Debug, Default)]
pub struct FakeTrail {
    facts: Mutex<Vec<DeletionFact>>,
}

impl FakeTrail {
    pub fn facts(&self) -> Vec<DeletionFact> {
        lock(&self.facts).clone()
    }
}

impl DeletionTrail for FakeTrail {
    fn record(&self, fact: DeletionFact) {
        lock(&self.facts).push(fact);
    }
}

/// The trace of the security events: those it was told, in their order.
#[derive(Debug, Default)]
pub struct FakeSecurityEvents {
    reported: Mutex<Vec<SecurityEvent>>,
}

impl FakeSecurityEvents {
    pub fn reported(&self) -> Vec<SecurityEvent> {
        lock(&self.reported).clone()
    }
}

impl SecurityEvents for FakeSecurityEvents {
    fn report(&self, event: SecurityEvent) {
        lock(&self.reported).push(event);
    }
}

/// The billing module as identity sees it: everybody is on Lite until a test puts them on a plan.
#[derive(Debug, Default)]
pub struct FakePlans {
    plans: Mutex<HashMap<UserId, Entitlements>>,
    unread: Mutex<usize>,
    pub outage: Outage,
}

impl FakePlans {
    pub fn put(&self, user: UserId, entitlements: Entitlements) {
        lock(&self.plans).insert(user, entitlements);
    }

    /// How many sign-ins and refreshes went on with Lite since their plan could not be read.
    pub fn unread(&self) -> usize {
        *lock(&self.unread)
    }
}

#[async_trait]
impl Plans for FakePlans {
    async fn of(&self, user: UserId) -> Result<Entitlements, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let plan = lock(&self.plans).get(&user).copied();
        Ok(plan.unwrap_or(Entitlements::lite()))
    }

    fn report_unread(&self, _error: &IdentityError) {
        *lock(&self.unread) += 1;
    }
}

/// The passkey library, which answers options and states of its own, and accepts every answer
/// until it is told to refuse them, or a sign-in's for its counter alone: a registration's as the
/// passkey of the credential it names, a sign-in's as changing the record to the one it is told
/// of, none until then. Its outage is a state or a record it cannot read. It keeps what the latest
/// registration's start was given, and the record the latest sign-in's answer was checked against.
#[derive(Debug, Default)]
pub struct FakePasskeys {
    refusing: AtomicBool,
    refusing_counters: AtomicBool,
    changed_record: Mutex<Option<PasskeyRecord>>,
    registration_started: Mutex<Option<(UserId, EmailAddress, Vec<CredentialId>)>>,
    checked_against: Mutex<Option<PasskeyRecord>>,
    pub outage: Outage,
}

impl FakePasskeys {
    /// Refuses every answer from now on.
    pub fn refuse(&self) {
        self.refusing.store(true, Ordering::SeqCst);
    }

    /// Accepts every sign-in's signature from now on, and refuses its counter.
    pub fn refuse_counters(&self) {
        self.refusing_counters.store(true, Ordering::SeqCst);
    }

    /// Answers every sign-in from now on as changing the passkey's record to `record`.
    pub fn change_record_to(&self, record: PasskeyRecord) {
        *lock(&self.changed_record) = Some(record);
    }

    /// The user, the name shown and the credentials excluded that the latest registration's start
    /// was given.
    pub fn registration_started_for(&self) -> Option<(UserId, EmailAddress, Vec<CredentialId>)> {
        lock(&self.registration_started).clone()
    }

    /// The record the latest sign-in's answer was checked against.
    pub fn checked_against(&self) -> Option<PasskeyRecord> {
        lock(&self.checked_against).clone()
    }

    fn check(&self) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        if self.refusing.load(Ordering::SeqCst) {
            Err(IdentityError::PasskeyInvalid)
        } else {
            Ok(())
        }
    }
}

// The options are JSON, as the verifier's are, so that a route can hand them on as an object.
fn started(kind: &str) -> (PasskeyOptions, PasskeyState) {
    (
        PasskeyOptions::new(format!(r#"{{"ceremony":"{kind}"}}"#))
            .expect("a fake's options are not empty"),
        PasskeyState::new(format!("{kind} state")).expect("a fake's state is not empty"),
    )
}

impl PasskeyVerifier for FakePasskeys {
    fn start_registration(
        &self,
        user: UserId,
        email: &EmailAddress,
        exclude: &[CredentialId],
    ) -> Result<(PasskeyOptions, PasskeyState), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        *lock(&self.registration_started) = Some((user, email.clone(), exclude.to_vec()));
        Ok(started("registration"))
    }

    fn finish_registration(
        &self,
        answer: &RegistrationAnswer,
        _state: &PasskeyState,
    ) -> Result<NewPasskey, IdentityError> {
        self.check()?;
        let record = format!("the record of {:?}", answer.credential_id.as_bytes());
        Ok(NewPasskey {
            credential_id: answer.credential_id.clone(),
            record: PasskeyRecord::new(record).expect("a fake's record is not empty"),
        })
    }

    fn start_sign_in(&self) -> Result<(PasskeyOptions, PasskeyState), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        Ok(started("sign-in"))
    }

    fn finish_sign_in(
        &self,
        _answer: &SignInAnswer,
        _state: &PasskeyState,
        record: &PasskeyRecord,
    ) -> Result<PasskeyCheck, IdentityError> {
        *lock(&self.checked_against) = Some(record.clone());
        self.check()?;
        if self.refusing_counters.load(Ordering::SeqCst) {
            return Ok(PasskeyCheck::CounterRefused);
        }
        Ok(PasskeyCheck::Verified(lock(&self.changed_record).clone()))
    }
}

/// The verifier, which vouches for the identity it is told of, whatever the token, and refuses
/// every token until then. Its outage is a provider's keys not loaded.
#[derive(Debug, Default)]
pub struct FakeVerifier {
    identity: Mutex<Option<ProviderIdentity>>,
    pub outage: Outage,
}

impl FakeVerifier {
    /// Accepts every token from now on, as `identity`'s.
    pub fn vouch_for(&self, identity: ProviderIdentity) {
        *lock(&self.identity) = Some(identity);
    }

    /// Refuses every token from now on.
    pub fn refuse(&self) {
        *lock(&self.identity) = None;
    }
}

impl IdTokenVerifier for FakeVerifier {
    fn verify(
        &self,
        _provider: Provider,
        _token: &IdToken,
        _nonce: &NonceDigest,
        _now: OffsetDateTime,
    ) -> Result<ProviderIdentity, IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        lock(&self.identity)
            .clone()
            .ok_or(IdentityError::IdTokenInvalid)
    }
}

/// The issuer, whose token names its user, the user's role and plan, its session and the time
/// of its sign-in, in clear.
#[derive(Debug, Default)]
pub struct FakeIssuer;

impl FakeIssuer {
    /// Whether `token` was issued for `user` as they stand: their id, their role and their plan.
    pub fn issued_for(token: &IssuedToken, user: &Me) -> bool {
        token
            .token
            .starts_with(&Self::subject(user.id, user.role, &user.entitlements))
    }

    /// The sign-in time `token` was issued with, to the nanosecond.
    pub fn signed_in_at(token: &IssuedToken) -> OffsetDateTime {
        let (_, nanos) = token.token.rsplit_once('/').expect("a fake token");
        OffsetDateTime::from_unix_timestamp_nanos(nanos.parse().expect("a number")).expect("a time")
    }

    /// Who asks with `token`: the user and the session it was issued for.
    pub fn asker(token: &IssuedToken) -> Asker {
        let mut parts = token.token.split('/');
        let user = parts.next().expect("a fake token");
        let session = parts.nth(2).expect("a fake token");
        Asker {
            user: UserId::parse(user).expect("a user's id"),
            session: SessionId::parse(session).expect("a session's id"),
        }
    }

    fn subject(user: UserId, role: Role, entitlements: &Entitlements) -> String {
        format!("{user}/{}/{}/", role.code(), entitlements.plan().code())
    }
}

impl AccessTokenIssuer for FakeIssuer {
    fn issue(
        &self,
        user: UserId,
        session: SessionId,
        role: Role,
        entitlements: Entitlements,
        signed_in_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<IssuedToken, IdentityError> {
        let subject = Self::subject(user, role, &entitlements);
        let signed_in_at = signed_in_at.unix_timestamp_nanos();
        Ok(IssuedToken {
            token: format!("{subject}{session}/{signed_in_at}"),
            expires_at: now + ACCESS_TOKEN_LIFETIME,
        })
    }
}

/// The queue of emails, which keeps each email it is handed. Its outage is a full queue.
#[derive(Debug, Default)]
pub struct FakeMailer {
    sent: Arc<Mutex<Vec<IdentityEmail>>>,
    pub outage: Outage,
}

impl FakeMailer {
    /// Every email queued, oldest first.
    pub fn sent(&self) -> Vec<IdentityEmail> {
        lock(&self.sent).clone()
    }

    /// The code of the latest email that carries one to `address`, as its reader would copy it.
    pub fn code_sent_to(&self, address: &EmailAddress) -> Option<Code> {
        let sent = lock(&self.sent);
        let email = sent
            .iter()
            .rev()
            .find(|email| email.kind() == EmailKind::SignInCode && email.to() == address)?;
        email
            .text()
            .split(|letter: char| !letter.is_ascii_digit())
            .find_map(|word| Code::parse(word).ok())
    }
}

impl IdentityMailer for FakeMailer {
    fn reserve(&self) -> Result<Box<dyn QueuePlace>, IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        Ok(Box::new(FakePlace {
            sent: Arc::clone(&self.sent),
        }))
    }
}

/// A place in the fake queue, which keeps the email it is filled with.
struct FakePlace {
    sent: Arc<Mutex<Vec<IdentityEmail>>>,
}

impl QueuePlace for FakePlace {
    fn fill(self: Box<Self>, email: IdentityEmail) {
        lock(&self.sent).push(email);
    }
}

/// The mail server of the job's emails, which keeps each email it takes. It refuses every email
/// to an address it is told to refuse, and each send, taken or refused, moves the fakes' clock by
/// the time it is told a send takes.
#[derive(Debug)]
pub struct FakeDeletionMailer {
    clock: Arc<FixedClock>,
    sent: Mutex<Vec<IdentityEmail>>,
    refused: Mutex<HashSet<EmailAddress>>,
    send_time: Mutex<Duration>,
}

impl FakeDeletionMailer {
    /// Every email the mail server took, oldest first.
    pub fn sent(&self) -> Vec<IdentityEmail> {
        lock(&self.sent).clone()
    }

    /// Refuses every email to `address` from now on.
    pub fn refuse(&self, address: &EmailAddress) {
        lock(&self.refused).insert(address.clone());
    }

    /// Makes each send take `time` on the fakes' clock.
    pub fn take(&self, time: Duration) {
        *lock(&self.send_time) = time;
    }
}

#[async_trait]
impl DeletionMailer for FakeDeletionMailer {
    async fn send(&self, email: IdentityEmail) -> Result<(), IdentityError> {
        self.clock.advance(*lock(&self.send_time));
        if lock(&self.refused).contains(email.to()) {
            return Err(IdentityError::Unavailable(down()));
        }
        lock(&self.sent).push(email);
        Ok(())
    }
}

/// Every fake, wired together on one clock, and the use cases built from them.
#[derive(Debug)]
pub struct Fakes {
    pub clock: Arc<FixedClock>,
    pub catalog: Arc<FakeCatalog>,
    pub database: Arc<FakeDatabase>,
    pub challenges: Arc<FakeChallenges>,
    pub limits: Arc<FakeLimits>,
    pub secrets: Arc<FakeSecrets>,
    pub digester: Arc<FakeDigester>,
    pub retention: Arc<FakeRetentionDigester>,
    pub issuer: Arc<FakeIssuer>,
    pub mailer: Arc<FakeMailer>,
    pub nonces: Arc<FakeNonces>,
    pub verifier: Arc<FakeVerifier>,
    pub ceremonies: Arc<FakeCeremonies>,
    pub passkeys: Arc<FakePasskeys>,
    pub trail: Arc<FakeTrail>,
    pub events: Arc<FakeSecurityEvents>,
    pub plans: Arc<FakePlans>,
    pub deletion_mailer: Arc<FakeDeletionMailer>,
}

impl Default for Fakes {
    /// The fakes at the Unix epoch, with `FIRST_CONSENT` published.
    fn default() -> Self {
        let clock = Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH));
        let catalog = Arc::new(FakeCatalog::new(clock.now()));
        Self {
            database: Arc::new(FakeDatabase {
                catalog: Arc::clone(&catalog),
                rows: Mutex::default(),
                outage: Outage::default(),
                passkey_outage: Outage::default(),
                deletion_outage: Outage::default(),
                due_outage: Outage::default(),
                script: Mutex::default(),
            }),
            deletion_mailer: Arc::new(FakeDeletionMailer {
                clock: Arc::clone(&clock),
                sent: Mutex::default(),
                refused: Mutex::default(),
                send_time: Mutex::default(),
            }),
            challenges: Arc::new(FakeChallenges {
                clock: Arc::clone(&clock),
                rows: Mutex::default(),
                outage: Outage::default(),
            }),
            nonces: Arc::new(FakeNonces {
                clock: Arc::clone(&clock),
                expiries: Mutex::default(),
                outage: Outage::default(),
            }),
            ceremonies: Arc::new(FakeCeremonies {
                clock: Arc::clone(&clock),
                held: Mutex::default(),
                outage: Outage::default(),
            }),
            verifier: Arc::default(),
            passkeys: Arc::default(),
            trail: Arc::default(),
            events: Arc::default(),
            plans: Arc::default(),
            clock,
            catalog,
            limits: Arc::default(),
            secrets: Arc::default(),
            digester: Arc::default(),
            retention: Arc::default(),
            issuer: Arc::default(),
            mailer: Arc::default(),
        }
    }
}

impl Fakes {
    /// The current consent's version.
    pub fn consent(&self) -> ConsentVersion {
        self.catalog.last().version
    }

    /// Signs `address` up or in from `PEER`, with the current consent and the code it is sent.
    pub async fn sign_in(&self, address: &EmailAddress) -> Result<SignedIn, IdentityError> {
        self.request_email_code()
            .execute(RequestEmailCodeInput {
                email: address.clone(),
                consent: self.consent(),
                peer: PEER,
            })
            .await?;
        let code = self
            .mailer
            .code_sent_to(address)
            .ok_or(IdentityError::CodeExpired)?;
        self.verify_email_code()
            .execute(VerifyEmailCodeInput {
                email: address.clone(),
                code,
                device_name: None,
                peer: PEER,
            })
            .await
    }

    /// Signs `address` up or in, and answers who asks from the session it starts.
    pub async fn asker(&self, address: &str) -> Asker {
        let address = EmailAddress::parse(address).expect("a valid address");
        let signed_in = self.sign_in(&address).await.expect("a sign-in");
        FakeIssuer::asker(&signed_in.access_token)
    }

    /// Stores a passkey of `credential(byte)` for `user`, as a registration before would have,
    /// whatever became of the session that asked for it, and answers its id.
    pub fn hold_passkey(&self, user: UserId, byte: u8) -> PasskeyId {
        let passkey = NewPasskey {
            credential_id: credential(byte),
            record: PasskeyRecord::new(format!("the record {byte}")).expect("not empty"),
        };
        lock(&self.database.rows)
            .hold(user, &passkey, None, self.clock.now())
            .expect("a passkey under the limit is held")
            .id
    }

    /// Takes down every port that can be down, so that a use case that calls any answers its code.
    pub fn take_every_port_down(&self) {
        for outage in [
            &self.catalog.outage,
            &self.database.outage,
            &self.challenges.outage,
            &self.limits.outage,
            &self.secrets.outage,
            &self.nonces.outage,
            &self.verifier.outage,
            &self.ceremonies.outage,
            &self.passkeys.outage,
            &self.mailer.outage,
            &self.plans.outage,
        ] {
            outage.set(true);
        }
    }

    pub fn get_consent(&self) -> GetConsent {
        GetConsent {
            catalog: self.catalog.clone(),
        }
    }

    pub fn request_email_code(&self) -> RequestEmailCode {
        RequestEmailCode {
            catalog: self.catalog.clone(),
            limits: self.limits.clone(),
            digester: self.digester.clone(),
            secrets: self.secrets.clone(),
            challenges: self.challenges.clone(),
            mailer: self.mailer.clone(),
        }
    }

    pub fn verify_email_code(&self) -> VerifyEmailCode {
        VerifyEmailCode {
            limits: self.limits.clone(),
            catalog: self.catalog.clone(),
            secrets: self.secrets.clone(),
            digester: self.digester.clone(),
            challenges: self.challenges.clone(),
            accounts: self.database.clone(),
            plans: self.plans.clone(),
            issuer: self.issuer.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn refresh_session(&self) -> RefreshSession {
        RefreshSession {
            secrets: self.secrets.clone(),
            digester: self.digester.clone(),
            sessions: self.database.clone(),
            plans: self.plans.clone(),
            issuer: self.issuer.clone(),
            events: self.events.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn sign_out(&self) -> SignOut {
        SignOut {
            digester: self.digester.clone(),
            sessions: self.database.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn list_sessions(&self) -> ListSessions {
        ListSessions {
            sessions: self.database.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn close_session(&self) -> CloseSession {
        CloseSession {
            sessions: self.database.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn close_other_sessions(&self) -> CloseOtherSessions {
        CloseOtherSessions {
            sessions: self.database.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_me(&self) -> GetMe {
        GetMe {
            accounts: self.database.clone(),
            plans: self.plans.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn issue_nonce(&self) -> IssueNonce {
        IssueNonce {
            limits: self.limits.clone(),
            secrets: self.secrets.clone(),
            digester: self.digester.clone(),
            nonces: self.nonces.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn sign_in_with_provider(&self) -> SignInWithProvider {
        SignInWithProvider {
            limits: self.limits.clone(),
            catalog: self.catalog.clone(),
            secrets: self.secrets.clone(),
            digester: self.digester.clone(),
            verifier: self.verifier.clone(),
            nonces: self.nonces.clone(),
            accounts: self.database.clone(),
            plans: self.plans.clone(),
            issuer: self.issuer.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn list_consents(&self) -> ListConsents {
        ListConsents {
            accounts: self.database.clone(),
        }
    }

    pub fn list_passkeys(&self) -> ListPasskeys {
        ListPasskeys {
            passkeys: self.database.clone(),
        }
    }

    pub fn remove_passkey(&self) -> RemovePasskey {
        RemovePasskey {
            passkeys: self.database.clone(),
            trail: self.trail.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn register_passkey(&self) -> RegisterPasskey {
        RegisterPasskey {
            ceremonies: self.ceremonies.clone(),
            passkeys: self.database.clone(),
            verifier: self.passkeys.clone(),
            mailer: self.mailer.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn sign_in_with_passkey(&self) -> SignInWithPasskey {
        SignInWithPasskey {
            secrets: self.secrets.clone(),
            digester: self.digester.clone(),
            ceremonies: self.ceremonies.clone(),
            passkeys: self.database.clone(),
            verifier: self.passkeys.clone(),
            plans: self.plans.clone(),
            issuer: self.issuer.clone(),
            events: self.events.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn start_passkey_registration(&self) -> StartPasskeyRegistration {
        StartPasskeyRegistration {
            limits: self.limits.clone(),
            passkeys: self.database.clone(),
            secrets: self.secrets.clone(),
            verifier: self.passkeys.clone(),
            ceremonies: self.ceremonies.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn start_passkey_sign_in(&self) -> StartPasskeySignIn {
        StartPasskeySignIn {
            limits: self.limits.clone(),
            secrets: self.secrets.clone(),
            verifier: self.passkeys.clone(),
            ceremonies: self.ceremonies.clone(),
        }
    }

    pub fn accept_consent(&self) -> AcceptConsent {
        AcceptConsent {
            catalog: self.catalog.clone(),
            accounts: self.database.clone(),
            plans: self.plans.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn set_account_details(&self) -> SetAccountDetails {
        SetAccountDetails {
            accounts: self.database.clone(),
        }
    }

    pub fn request_deletion(&self) -> RequestDeletion {
        RequestDeletion {
            accounts: self.database.clone(),
            retention: self.retention.clone(),
            deletions: self.database.clone(),
            trail: self.trail.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn cancel_deletion(&self) -> CancelDeletion {
        CancelDeletion {
            deletions: self.database.clone(),
            accounts: self.database.clone(),
            plans: self.plans.clone(),
            trail: self.trail.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn find_retained_consents(&self) -> FindRetainedConsents {
        FindRetainedConsents {
            retention: self.retention.clone(),
            deletions: self.database.clone(),
        }
    }

    pub fn purge_due_accounts(&self) -> PurgeDueAccounts {
        PurgeDueAccounts {
            deletions: self.database.clone(),
            mailer: self.deletion_mailer.clone(),
            trail: self.trail.clone(),
            clock: self.clock.clone(),
            failed_last: FailedPurges::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::domain::ceremony::{CEREMONY_LIFETIME, CeremonyKind};

    fn digest(fakes: &Fakes) -> NonceDigest {
        let nonce = fakes.secrets.nonce().unwrap();
        fakes.digester.nonce(&nonce)
    }

    fn ana() -> ProviderIdentity {
        ProviderIdentity {
            provider: Provider::Google,
            subject: "1234567890".to_owned(),
            email: Some("ana@gmail.com".to_owned()),
            email_verified: true,
            hosted_domain: None,
        }
    }

    fn verify(fakes: &Fakes) -> Result<ProviderIdentity, IdentityError> {
        let token = IdToken::parse("eyJ.eyJ.sig").unwrap();
        fakes
            .verifier
            .verify(Provider::Google, &token, &digest(fakes), fakes.clock.now())
    }

    #[test]
    fn each_nonce_drawn_differs_and_digests_apart() {
        let fakes = Fakes::default();
        let (first, second) = (
            fakes.secrets.nonce().unwrap(),
            fakes.secrets.nonce().unwrap(),
        );

        assert_ne!(first, second);
        assert_ne!(fakes.digester.nonce(&first), fakes.digester.nonce(&second));
        assert!(Nonce::parse(first.as_str()).is_ok());
    }

    #[tokio::test]
    async fn a_nonce_is_consumed_once() {
        let fakes = Fakes::default();
        let nonce = digest(&fakes);
        fakes.nonces.store(&nonce, Nonce::LIFETIME).await.unwrap();

        assert!(fakes.nonces.holds(&nonce));
        assert!(fakes.nonces.consume(&nonce).await.unwrap());
        assert!(!fakes.nonces.consume(&nonce).await.unwrap());
        assert!(!fakes.nonces.holds(&nonce));
    }

    #[tokio::test]
    async fn a_nonce_expires_at_the_end_of_its_lifetime() {
        let fakes = Fakes::default();
        let nonce = digest(&fakes);
        fakes.nonces.store(&nonce, Nonce::LIFETIME).await.unwrap();

        fakes.clock.advance(Nonce::LIFETIME - Duration::SECOND);
        assert!(fakes.nonces.holds(&nonce));
        fakes.clock.advance(Duration::SECOND);
        assert!(!fakes.nonces.holds(&nonce));
        assert!(!fakes.nonces.consume(&nonce).await.unwrap());
    }

    #[tokio::test]
    async fn a_nonce_held_already_is_refused_and_kept_as_it_was() {
        let fakes = Fakes::default();
        let nonce = digest(&fakes);
        fakes.nonces.store(&nonce, Nonce::LIFETIME).await.unwrap();
        fakes.clock.advance(Duration::MINUTE);

        let again = fakes.nonces.store(&nonce, Nonce::LIFETIME).await;

        assert_eq!(again.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        fakes.clock.advance(Nonce::LIFETIME - Duration::MINUTE);
        assert!(!fakes.nonces.holds(&nonce));
    }

    #[tokio::test]
    async fn a_nonce_expired_is_kept_again() {
        let fakes = Fakes::default();
        let nonce = digest(&fakes);
        fakes.nonces.store(&nonce, Nonce::LIFETIME).await.unwrap();
        fakes.clock.advance(Nonce::LIFETIME);

        fakes.nonces.store(&nonce, Nonce::LIFETIME).await.unwrap();

        assert!(fakes.nonces.holds(&nonce));
        assert!(fakes.nonces.consume(&nonce).await.unwrap());
    }

    #[tokio::test]
    async fn the_nonces_down_neither_store_nor_consume() {
        let fakes = Fakes::default();
        let nonce = digest(&fakes);
        fakes.nonces.store(&nonce, Nonce::LIFETIME).await.unwrap();
        fakes.nonces.outage.set(true);

        let stored = fakes.nonces.store(&digest(&fakes), Nonce::LIFETIME).await;
        let consumed = fakes.nonces.consume(&nonce).await;

        assert_eq!(stored.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        assert_eq!(consumed.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        assert!(fakes.nonces.holds(&nonce));
    }

    #[test]
    fn the_verifier_refuses_every_token_until_told_whom_to_vouch_for() {
        let fakes = Fakes::default();

        assert_eq!(verify(&fakes).unwrap_err().code(), "ID_TOKEN_INVALID");
        fakes.verifier.vouch_for(ana());
        assert_eq!(verify(&fakes).unwrap(), ana());
        fakes.verifier.refuse();
        assert_eq!(verify(&fakes).unwrap_err().code(), "ID_TOKEN_INVALID");
    }

    #[test]
    fn the_verifier_without_its_key_sets_is_unavailable() {
        let fakes = Fakes::default();
        fakes.verifier.vouch_for(ana());
        fakes.verifier.outage.set(true);

        assert_eq!(verify(&fakes).unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
    }

    fn ceremony(kind: CeremonyKind) -> Ceremony {
        Ceremony {
            kind,
            state: PasskeyState::new("the state".to_owned()).unwrap(),
        }
    }

    fn record(text: &str) -> PasskeyRecord {
        PasskeyRecord::new(text.to_owned()).unwrap()
    }

    fn new_passkey(byte: u8) -> NewPasskey {
        NewPasskey {
            credential_id: credential(byte),
            record: record("the record"),
        }
    }

    fn registration_answer() -> RegistrationAnswer {
        RegistrationAnswer {
            credential_id: credential(7),
            client_data: vec![1],
            attestation_object: vec![2],
        }
    }

    fn sign_in_answer() -> SignInAnswer {
        SignInAnswer {
            credential_id: credential(7),
            client_data: vec![1],
            authenticator_data: vec![2],
            signature: vec![3],
            user_handle: UserId::generate(),
        }
    }

    /// Registers a passkey of `credential(byte)` for `asker` now, on a device without a name.
    async fn register(
        fakes: &Fakes,
        asker: Asker,
        byte: u8,
    ) -> Result<Registration, IdentityError> {
        fakes
            .database
            .register(
                asker,
                &new_passkey(byte),
                None,
                fakes.clock.now(),
                SessionLifetimes::STANDARD,
            )
            .await
    }

    #[test]
    fn each_ceremony_id_drawn_differs() {
        let fakes = Fakes::default();
        let (first, second) = (
            fakes.secrets.ceremony().unwrap(),
            fakes.secrets.ceremony().unwrap(),
        );

        assert_ne!(first, second);
        assert!(CeremonyId::parse(first.as_str()).is_ok());
    }

    #[tokio::test]
    async fn a_ceremony_is_taken_once() {
        let fakes = Fakes::default();
        let id = fakes.secrets.ceremony().unwrap();
        let held = ceremony(CeremonyKind::SignIn);
        fakes
            .ceremonies
            .store(&id, &held, CEREMONY_LIFETIME)
            .await
            .unwrap();

        assert_eq!(fakes.ceremonies.take(&id).await.unwrap(), Some(held));
        assert_eq!(fakes.ceremonies.take(&id).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_ceremony_expires_at_the_end_of_its_lifetime() {
        let fakes = Fakes::default();
        let (live, expired) = (
            fakes.secrets.ceremony().unwrap(),
            fakes.secrets.ceremony().unwrap(),
        );
        let held = ceremony(CeremonyKind::SignIn);
        for id in [&live, &expired] {
            fakes
                .ceremonies
                .store(id, &held, CEREMONY_LIFETIME)
                .await
                .unwrap();
        }

        fakes.clock.advance(CEREMONY_LIFETIME - Duration::SECOND);
        assert_eq!(fakes.ceremonies.take(&live).await.unwrap(), Some(held));
        fakes.clock.advance(Duration::SECOND);
        assert_eq!(fakes.ceremonies.take(&expired).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_ceremony_id_held_already_is_refused_and_kept_as_it_was() {
        let fakes = Fakes::default();
        let id = fakes.secrets.ceremony().unwrap();
        let first = ceremony(CeremonyKind::SignIn);
        fakes
            .ceremonies
            .store(&id, &first, CEREMONY_LIFETIME)
            .await
            .unwrap();

        let again = fakes
            .ceremonies
            .store(
                &id,
                &ceremony(CeremonyKind::Registration(UserId::generate())),
                CEREMONY_LIFETIME,
            )
            .await;

        assert_eq!(again.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        assert_eq!(fakes.ceremonies.take(&id).await.unwrap(), Some(first));
    }

    #[tokio::test]
    async fn a_ceremony_id_expired_is_kept_again() {
        let fakes = Fakes::default();
        let id = fakes.secrets.ceremony().unwrap();
        let second = ceremony(CeremonyKind::Registration(UserId::generate()));
        fakes
            .ceremonies
            .store(&id, &ceremony(CeremonyKind::SignIn), CEREMONY_LIFETIME)
            .await
            .unwrap();
        fakes.clock.advance(CEREMONY_LIFETIME);

        fakes
            .ceremonies
            .store(&id, &second, CEREMONY_LIFETIME)
            .await
            .unwrap();

        assert_eq!(fakes.ceremonies.take(&id).await.unwrap(), Some(second));
    }

    #[tokio::test]
    async fn the_ceremonies_down_neither_store_nor_take() {
        let fakes = Fakes::default();
        let id = fakes.secrets.ceremony().unwrap();
        let held = ceremony(CeremonyKind::SignIn);
        fakes
            .ceremonies
            .store(&id, &held, CEREMONY_LIFETIME)
            .await
            .unwrap();
        fakes.ceremonies.outage.set(true);

        let other = fakes.secrets.ceremony().unwrap();
        let stored = fakes
            .ceremonies
            .store(&other, &held, CEREMONY_LIFETIME)
            .await;
        let taken = fakes.ceremonies.take(&id).await;

        assert_eq!(stored.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        assert_eq!(taken.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        fakes.ceremonies.outage.set(false);
        assert_eq!(fakes.ceremonies.take(&id).await.unwrap(), Some(held));
    }

    #[test]
    fn the_passkey_library_accepts_every_answer_until_told_to_refuse() {
        let fakes = Fakes::default();
        let ana = EmailAddress::parse("ana@example.com").unwrap();
        let (options, state) = fakes
            .passkeys
            .start_registration(UserId::generate(), &ana, &[credential(1)])
            .unwrap();
        let (sign_in_options, _) = fakes.passkeys.start_sign_in().unwrap();
        let registered = fakes
            .passkeys
            .finish_registration(&registration_answer(), &state)
            .unwrap();
        let finish = || {
            fakes
                .passkeys
                .finish_sign_in(&sign_in_answer(), &state, &registered.record)
        };

        assert_ne!(options, sign_in_options);
        assert_eq!(registered.credential_id, credential(7));
        assert_eq!(finish().unwrap(), PasskeyCheck::Verified(None));
        fakes.passkeys.change_record_to(record("the next record"));
        assert_eq!(
            finish().unwrap(),
            PasskeyCheck::Verified(Some(record("the next record")))
        );
        fakes.passkeys.refuse_counters();
        assert_eq!(finish().unwrap(), PasskeyCheck::CounterRefused);
        fakes.passkeys.refuse();
        let refused = fakes
            .passkeys
            .finish_registration(&registration_answer(), &state);
        assert_eq!(refused.unwrap_err().code(), "PASSKEY_INVALID");
        assert_eq!(finish().unwrap_err().code(), "PASSKEY_INVALID");
    }

    #[test]
    fn the_passkey_library_that_cannot_read_is_unavailable() {
        let fakes = Fakes::default();
        let ana = EmailAddress::parse("ana@example.com").unwrap();
        let state = PasskeyState::new("the state".to_owned()).unwrap();
        fakes.passkeys.outage.set(true);

        let failures = [
            fakes
                .passkeys
                .start_registration(UserId::generate(), &ana, &[])
                .map(drop)
                .unwrap_err(),
            fakes
                .passkeys
                .finish_registration(&registration_answer(), &state)
                .map(drop)
                .unwrap_err(),
            fakes.passkeys.start_sign_in().map(drop).unwrap_err(),
            fakes
                .passkeys
                .finish_sign_in(&sign_in_answer(), &state, &record("the record"))
                .map(drop)
                .unwrap_err(),
        ];

        for failure in failures {
            assert_eq!(failure.code(), "IDENTITY_UNAVAILABLE");
        }
    }

    #[tokio::test]
    async fn a_passkey_registered_is_found_and_listed_for_its_user() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let before = fakes.database.registration_context(ana.user).await.unwrap();

        let registered = register(&fakes, ana, 1).await.unwrap().passkey;

        assert_eq!(before.email.as_str(), "ana@example.com");
        assert!(before.credentials.is_empty());
        assert_eq!(registered.created_at, fakes.clock.now());
        let found = fakes.database.find(&credential(1)).await.unwrap();
        let expected = StoredPasskey {
            id: registered.id,
            user: ana.user,
            record: record("the record"),
        };
        assert_eq!(found, Some(expected));
        let after = fakes.database.registration_context(ana.user).await.unwrap();
        assert_eq!(after.credentials, vec![credential(1)]);
        assert_eq!(fakes.database.find(&credential(2)).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_credential_id_registered_already_is_refused_for_every_user() {
        let fakes = Fakes::default();
        let (ana, bea) = (
            fakes.asker("ana@example.com").await,
            fakes.asker("bea@example.com").await,
        );
        register(&fakes, ana, 1).await.unwrap();

        let again = register(&fakes, ana, 1).await;
        let by_another = register(&fakes, bea, 1).await;

        assert_eq!(again.unwrap_err().code(), "PASSKEY_ALREADY_REGISTERED");
        assert_eq!(by_another.unwrap_err().code(), "PASSKEY_ALREADY_REGISTERED");
        let found = fakes.database.find(&credential(1)).await.unwrap().unwrap();
        assert_eq!(found.user, ana.user);
        let context = fakes.database.registration_context(bea.user).await.unwrap();
        assert!(context.credentials.is_empty());
    }

    #[tokio::test]
    async fn a_user_holds_at_most_the_limit_of_passkeys() {
        let fakes = Fakes::default();
        let (ana, bea) = (
            fakes.asker("ana@example.com").await,
            fakes.asker("bea@example.com").await,
        );
        for byte in 1..=5 {
            register(&fakes, ana, byte).await.unwrap();
        }

        let sixth = register(&fakes, ana, 6).await;

        assert_eq!(sixth.unwrap_err().code(), "PASSKEY_LIMIT_REACHED");
        assert_eq!(fakes.database.find(&credential(6)).await.unwrap(), None);
        register(&fakes, bea, 6).await.unwrap();
    }

    #[tokio::test]
    async fn a_passkey_signs_in_without_recording_consent() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        register(&fakes, ana, 1).await.unwrap();
        let held = fakes.database.find(&credential(1)).await.unwrap().unwrap();
        fakes.catalog.publish("v2", fakes.clock.now());
        let token = TokenHash::from_bytes([9; 32]);

        let signed = fakes
            .database
            .sign_in(&held, None, unnamed(token), fakes.clock.now())
            .await
            .unwrap();

        assert!(!signed.new_user);
        assert_eq!(signed.account.id, ana.user);
        assert_eq!(signed.account.consent_version.as_str(), FIRST_CONSENT);
        assert!(!signed.account.consent_current);
        let rotated = fakes
            .database
            .rotate(
                token,
                TokenHash::from_bytes([10; 32]),
                fakes.clock.now(),
                SessionLifetimes::STANDARD,
            )
            .await
            .unwrap();
        assert!(
            matches!(rotated, Refreshed::Rotated(rotated) if rotated.session == signed.session)
        );
        let unchanged = fakes.database.find(&credential(1)).await.unwrap();
        assert_eq!(
            unchanged.map(|stored| stored.record),
            Some(record("the record"))
        );
    }

    #[tokio::test]
    async fn a_passkey_sign_in_replaces_the_record_it_is_given() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        register(&fakes, ana, 1).await.unwrap();
        let held = fakes.database.find(&credential(1)).await.unwrap().unwrap();

        fakes
            .database
            .sign_in(
                &held,
                Some(&record("the next record")),
                unnamed(TokenHash::from_bytes([9; 32])),
                fakes.clock.now(),
            )
            .await
            .unwrap();

        let changed = fakes.database.find(&credential(1)).await.unwrap();
        assert_eq!(
            changed.map(|stored| stored.record),
            Some(record("the next record"))
        );
    }

    #[tokio::test]
    async fn each_sign_in_keeps_the_name_of_its_device() {
        let fakes = Fakes::default();
        let (database, now) = (&fakes.database, fakes.clock.now());
        let consent = fakes.consent();
        let address = EmailAddress::parse("ana@gmail.com").unwrap();
        let named = |n, name| NewSession {
            token: TokenHash::from_bytes([n; 32]),
            device_name: Some(DeviceName::parse(name).unwrap()),
        };

        let signed = database
            .sign_up_or_in(&address, &consent, named(1, "Phone"), now)
            .await
            .unwrap();
        let user = signed.account.id;
        let asker = Asker {
            user,
            session: signed.session,
        };
        register(&fakes, asker, 1).await.unwrap();
        let held = database.find(&credential(1)).await.unwrap().unwrap();
        database
            .sign_in_with_provider(&ana(), &consent, named(2, "Tablet"), now)
            .await
            .unwrap();
        database
            .sign_in(&held, None, named(3, "Laptop"), now)
            .await
            .unwrap();
        database
            .sign_in(&held, None, unnamed(TokenHash::from_bytes([4; 32])), now)
            .await
            .unwrap();

        let names = database.device_names_of(user);
        let names: Vec<_> = names
            .iter()
            .map(|name| name.as_ref().map(DeviceName::as_str))
            .collect();
        assert_eq!(names, [Some("Phone"), Some("Tablet"), Some("Laptop"), None]);
    }

    #[tokio::test]
    async fn the_passkeys_down_answer_identity_unavailable() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let now = fakes.clock.now();
        register(&fakes, ana, 1).await.unwrap();
        let held = fakes.database.find(&credential(1)).await.unwrap().unwrap();
        fakes.database.passkey_outage.set(true);

        let token = TokenHash::from_bytes([9; 32]);
        let failures = [
            fakes
                .database
                .registration_context(ana.user)
                .await
                .map(drop)
                .unwrap_err(),
            fakes
                .database
                .find(&credential(1))
                .await
                .map(drop)
                .unwrap_err(),
            register(&fakes, ana, 2).await.map(drop).unwrap_err(),
            fakes
                .database
                .sign_in(&held, None, unnamed(token), now)
                .await
                .map(drop)
                .unwrap_err(),
        ];

        for failure in failures {
            assert_eq!(failure.code(), "IDENTITY_UNAVAILABLE");
        }
        assert!(fakes.database.me(ana.user).await.is_ok());
        fakes.database.passkey_outage.set(false);
        fakes.database.outage.set(true);
        let found = fakes.database.find(&credential(1)).await;
        assert_eq!(found.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
    }
}
