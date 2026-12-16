//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. Each keeps to its port's contract as the real adapter will: the sessions decide a
//! refresh with `rotation::decide`, and the challenges count an attempt before they compare and
//! an address's wrong guesses in each window.
#![allow(clippy::expect_used)] // test support: the fakes parse fixed values of their own, which cannot fail

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::{Clock, Entitlements, FixedClock, Role, UserId};
use thiserror::Error;
use time::{Duration, OffsetDateTime};

use crate::application::{
    AcceptConsent, GetConsent, GetMe, IssueNonce, RefreshSession, RequestEmailCode,
    RequestEmailCodeInput, SignInWithProvider, SignOut, VerifyEmailCode, VerifyEmailCodeInput,
};
use crate::domain::account::Account;
use crate::domain::code::{Code, Guesses};
use crate::domain::code_email::CodeEmail;
use crate::domain::consent::{Consent, ConsentVersion};
use crate::domain::digests::{AddressDigest, CodeDigest, NonceDigest, TokenHash};
use crate::domain::email_address::EmailAddress;
use crate::domain::errors::{Cause, IdentityError};
use crate::domain::id_token::IdToken;
use crate::domain::linking::{self, Linking};
use crate::domain::nonce::Nonce;
use crate::domain::provider::Provider;
use crate::domain::provider_identity::ProviderIdentity;
use crate::domain::refresh_token::RefreshToken;
use crate::domain::rotation::{self, PresentedToken, RefreshState, Rotation};
use crate::domain::session::{Session, SessionId, SessionLifetimes};
use crate::domain::sign_in::{ACCESS_TOKEN_LIFETIME, IssuedToken, Me, SignedIn};
use crate::ports::{
    AccessTokenIssuer, AccountStore, Attempt, CodeChallenges, CodeMailer, ConsentCatalog, Digester,
    IdTokenVerifier, NonceStore, QueuePlace, Rotated, SecretSource, SessionStore, SignInLimits,
    SignedUpOrIn,
};

/// The client's address of every request the fakes' helpers make.
pub const PEER: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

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
    current: Mutex<Consent>,
    pub outage: Outage,
}

impl FakeCatalog {
    fn new(now: OffsetDateTime) -> Self {
        Self {
            current: Mutex::new(consent(FIRST_CONSENT, now)),
            outage: Outage::default(),
        }
    }

    /// Publishes a new version, which becomes the current one.
    pub fn publish(&self, version: &str, now: OffsetDateTime) {
        *lock(&self.current) = consent(version, now);
    }

    fn version(&self) -> ConsentVersion {
        lock(&self.current).version.clone()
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
        Ok(lock(&self.current).clone())
    }
}

#[derive(Debug, Clone)]
struct AccountRow {
    email: EmailAddress,
    consent: ConsentVersion,
    created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenRow {
    Live,
    Replaced { at: OffsetDateTime, by: TokenHash },
    Retired,
}

#[derive(Debug, Default)]
struct Rows {
    accounts: HashMap<UserId, AccountRow>,
    /// The user of each provider's subject.
    identities: HashMap<(Provider, String), UserId>,
    sessions: HashMap<SessionId, Session>,
    tokens: HashMap<TokenHash, (SessionId, TokenRow)>,
}

impl Rows {
    fn user_of(&self, email: &EmailAddress) -> Option<UserId> {
        self.accounts
            .iter()
            .find(|(_, row)| row.email == *email)
            .map(|(id, _)| *id)
    }

    fn create(
        &mut self,
        email: EmailAddress,
        consent: &ConsentVersion,
        now: OffsetDateTime,
    ) -> UserId {
        let id = UserId::generate();
        self.accounts.insert(
            id,
            AccountRow {
                email,
                consent: consent.clone(),
                created_at: now,
            },
        );
        id
    }

    fn start(&mut self, user: UserId, token: TokenHash, now: OffsetDateTime) -> SessionId {
        let id = SessionId::generate();
        let session = Session {
            id,
            user,
            created_at: now,
            last_used_at: now,
            revoked: false,
        };
        self.sessions.insert(id, session);
        self.tokens.insert(token, (id, TokenRow::Live));
        id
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

    fn revoke(&mut self, session: SessionId) {
        self.sessions
            .entry(session)
            .and_modify(|session| session.revoked = true);
    }
}

/// The accounts, their providers' identities, the sessions and their chains of refresh tokens, in
/// one store as they are in Postgres: each step holds the one lock, as the real one is one
/// transaction, and an outage fails them all. A sign-in with a provider decides with
/// `linking::decide`, as the real one does. `consent_current` is read against the catalog, as the SQL reads it.
#[derive(Debug)]
pub struct FakeDatabase {
    catalog: Arc<FakeCatalog>,
    rows: Mutex<Rows>,
    pub outage: Outage,
}

impl FakeDatabase {
    fn account(&self, rows: &Rows, id: UserId) -> Result<Account, IdentityError> {
        let row = rows
            .accounts
            .get(&id)
            .ok_or_else(|| IdentityError::Unavailable(down()))?;
        Ok(Account {
            id,
            email: row.email.clone(),
            role: Role::Trader,
            consent_version: row.consent.clone(),
            consent_current: row.consent == self.catalog.version(),
            created_at: row.created_at,
        })
    }

    /// The end of a sign-in's step: the user's acceptance of `consent`, and a session.
    fn signed(
        &self,
        rows: &mut Rows,
        (id, new_user): (UserId, bool),
        consent: &ConsentVersion,
        token: TokenHash,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        if let Some(row) = rows.accounts.get_mut(&id) {
            row.consent = consent.clone();
        }
        let session = rows.start(id, token, now);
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
        token: TokenHash,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        let user = match rows.user_of(email) {
            Some(found) => (found, false),
            None => (rows.create(email.clone(), consent, now), true),
        };
        self.signed(&mut rows, user, consent, token, now)
    }

    async fn sign_in_with_provider(
        &self,
        identity: &ProviderIdentity,
        consent: &ConsentVersion,
        token: TokenHash,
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
                let user = rows.create(email, consent, now);
                rows.identities.insert(key, user);
                (user, true)
            }
            Linking::Refuse => return Err(IdentityError::EmailNotVerified),
        };
        self.signed(&mut rows, user, consent, token, now)
    }

    async fn me(&self, user: UserId) -> Result<Account, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        self.account(&lock(&self.rows), user)
    }

    async fn accept(
        &self,
        user: UserId,
        consent: &ConsentVersion,
        _now: OffsetDateTime,
    ) -> Result<Account, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        if let Some(row) = rows.accounts.get_mut(&user) {
            row.consent = consent.clone();
        }
        self.account(&rows, user)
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
    ) -> Result<Option<Rotated>, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        let Some(&(id, row)) = rows.tokens.get(&presented) else {
            return Ok(None);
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
            (Rotation::Revoke(_), _) => {
                rows.revoke(id);
                return Ok(None);
            }
            _ => return Ok(None),
        }
        rows.tokens.insert(replacement, (id, TokenRow::Live));
        rows.sessions
            .entry(id)
            .and_modify(|session| session.last_used_at = now);
        Ok(Some(Rotated {
            session: id,
            created_at: state.session.created_at,
            account: self.account(&rows, state.session.user)?,
        }))
    }

    async fn end(&self, token: TokenHash, _now: OffsetDateTime) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        if let Some(&(id, _)) = rows.tokens.get(&token) {
            rows.revoke(id);
        }
        Ok(())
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
    sent: Arc<Mutex<Vec<CodeEmail>>>,
    pub outage: Outage,
}

impl FakeMailer {
    /// Every email queued, oldest first.
    pub fn sent(&self) -> Vec<CodeEmail> {
        lock(&self.sent).clone()
    }

    /// The code of the latest email to `address`, as its reader would copy it.
    pub fn code_sent_to(&self, address: &EmailAddress) -> Option<Code> {
        let sent = lock(&self.sent);
        let email = sent.iter().rev().find(|email| email.to() == address)?;
        email
            .text()
            .split(|letter: char| !letter.is_ascii_digit())
            .find_map(|word| Code::parse(word).ok())
    }
}

impl CodeMailer for FakeMailer {
    fn reserve(&self) -> Result<Box<dyn QueuePlace>, IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        Ok(Box::new(FakePlace {
            sent: Arc::clone(&self.sent),
        }))
    }
}

/// A place in the fake queue, which keeps the email it is filled with.
struct FakePlace {
    sent: Arc<Mutex<Vec<CodeEmail>>>,
}

impl QueuePlace for FakePlace {
    fn fill(self: Box<Self>, email: CodeEmail) {
        lock(&self.sent).push(email);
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
    pub issuer: Arc<FakeIssuer>,
    pub mailer: Arc<FakeMailer>,
    pub nonces: Arc<FakeNonces>,
    pub verifier: Arc<FakeVerifier>,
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
            verifier: Arc::default(),
            clock,
            catalog,
            limits: Arc::default(),
            secrets: Arc::default(),
            digester: Arc::default(),
            issuer: Arc::default(),
            mailer: Arc::default(),
        }
    }
}

impl Fakes {
    /// The current consent's version.
    pub fn consent(&self) -> ConsentVersion {
        self.catalog.version()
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
                peer: PEER,
            })
            .await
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
            issuer: self.issuer.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn refresh_session(&self) -> RefreshSession {
        RefreshSession {
            secrets: self.secrets.clone(),
            digester: self.digester.clone(),
            sessions: self.database.clone(),
            issuer: self.issuer.clone(),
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

    pub fn get_me(&self) -> GetMe {
        GetMe {
            accounts: self.database.clone(),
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
            issuer: self.issuer.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn accept_consent(&self) -> AcceptConsent {
        AcceptConsent {
            catalog: self.catalog.clone(),
            accounts: self.database.clone(),
            clock: self.clock.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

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
}
