//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. Each keeps to its port's contract as the real adapter will: the sessions decide a
//! refresh with `rotation::decide`, and the challenges count an attempt before they compare.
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
    AcceptConsent, GetConsent, GetMe, RefreshSession, RequestEmailCode, RequestEmailCodeInput,
    SignOut, VerifyEmailCode, VerifyEmailCodeInput,
};
use crate::domain::account::Account;
use crate::domain::code::Code;
use crate::domain::code_email::CodeEmail;
use crate::domain::consent::{Consent, ConsentVersion};
use crate::domain::digests::{AddressDigest, CodeDigest, TokenHash};
use crate::domain::email_address::EmailAddress;
use crate::domain::errors::{Cause, IdentityError};
use crate::domain::refresh_token::RefreshToken;
use crate::domain::rotation::{self, PresentedToken, RefreshState, Rotation};
use crate::domain::session::{Session, SessionId, SessionLifetimes};
use crate::domain::sign_in::{ACCESS_TOKEN_LIFETIME, IssuedToken, SignedIn};
use crate::ports::{
    AccessTokenIssuer, AccountStore, Attempt, CodeChallenges, CodeMailer, ConsentCatalog, Digester,
    Rotated, SecretSource, SessionStore, SignInLimits, SignedUpOrIn,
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

/// The accounts, which start their sessions in `FakeSessions` as the real store does in its
/// transaction, and read `consent_current` against the catalog.
#[derive(Debug)]
pub struct FakeAccounts {
    catalog: Arc<FakeCatalog>,
    sessions: Arc<FakeSessions>,
    rows: Mutex<HashMap<UserId, AccountRow>>,
    pub outage: Outage,
}

impl FakeAccounts {
    fn account(&self, id: UserId, row: AccountRow) -> Account {
        Account {
            id,
            email: row.email,
            role: Role::Trader,
            consent_current: row.consent == self.catalog.version(),
            consent_version: row.consent,
            created_at: row.created_at,
        }
    }
}

#[async_trait]
impl AccountStore for FakeAccounts {
    async fn sign_up_or_in(
        &self,
        email: &EmailAddress,
        consent: &ConsentVersion,
        token: TokenHash,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        let found = rows
            .iter()
            .find(|(_, row)| row.email == *email)
            .map(|(id, _)| *id);
        let new_user = found.is_none();
        let id = found.unwrap_or_else(UserId::generate);
        let row = rows.entry(id).or_insert_with(|| AccountRow {
            email: email.clone(),
            consent: consent.clone(),
            created_at: now,
        });
        row.consent = consent.clone();
        let row = row.clone();
        drop(rows);
        let session = self.sessions.start(id, token, now);
        Ok(SignedUpOrIn {
            account: self.account(id, row),
            new_user,
            session,
        })
    }

    async fn me(&self, user: UserId) -> Result<Account, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let row = lock(&self.rows).get(&user).cloned();
        let row = row.ok_or_else(|| IdentityError::Unavailable(down()))?;
        Ok(self.account(user, row))
    }

    async fn accept(
        &self,
        user: UserId,
        consent: &ConsentVersion,
        _now: OffsetDateTime,
    ) -> Result<Account, IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        let row = rows
            .get_mut(&user)
            .ok_or_else(|| IdentityError::Unavailable(down()))?;
        row.consent = consent.clone();
        let row = row.clone();
        drop(rows);
        Ok(self.account(user, row))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenRow {
    Live,
    Replaced { at: OffsetDateTime, by: TokenHash },
    Retired,
}

#[derive(Debug, Default)]
struct SessionRows {
    sessions: HashMap<SessionId, Session>,
    tokens: HashMap<TokenHash, (SessionId, TokenRow)>,
}

impl SessionRows {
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
}

/// The sessions and their chains of refresh tokens.
#[derive(Debug, Default)]
pub struct FakeSessions {
    rows: Mutex<SessionRows>,
    pub outage: Outage,
}

impl FakeSessions {
    fn start(&self, user: UserId, token: TokenHash, now: OffsetDateTime) -> SessionId {
        let id = SessionId::generate();
        let mut rows = lock(&self.rows);
        rows.sessions.insert(
            id,
            Session {
                id,
                user,
                created_at: now,
                last_used_at: now,
                revoked: false,
            },
        );
        rows.tokens.insert(token, (id, TokenRow::Live));
        id
    }
}

#[async_trait]
impl SessionStore for FakeSessions {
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
                rows.tokens.insert(
                    presented,
                    (
                        id,
                        TokenRow::Replaced {
                            at: now,
                            by: replacement,
                        },
                    ),
                );
            }
            (Rotation::RotateAgain, TokenRow::Replaced { by, .. }) => {
                rows.tokens.insert(by, (id, TokenRow::Retired));
            }
            (Rotation::Revoke(_), _) => {
                rows.sessions
                    .entry(id)
                    .and_modify(|session| session.revoked = true);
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
            user: state.session.user,
        }))
    }

    async fn end(&self, token: TokenHash, _now: OffsetDateTime) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::Unavailable)?;
        let mut rows = lock(&self.rows);
        if let Some(&(id, _)) = rows.tokens.get(&token) {
            rows.sessions
                .entry(id)
                .and_modify(|session| session.revoked = true);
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

/// The challenges, which expire on the clock they are given.
#[derive(Debug)]
pub struct FakeChallenges {
    clock: Arc<FixedClock>,
    rows: Mutex<HashMap<AddressDigest, Challenge>>,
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
        lock(&self.rows).insert(address, challenge);
        Ok(())
    }

    async fn attempt(
        &self,
        address: AddressDigest,
        code: CodeDigest,
        max: u32,
    ) -> Result<Attempt, IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        let now = self.clock.now();
        let mut rows = lock(&self.rows);
        rows.retain(|_, challenge| challenge.expires_at > now);
        let Some(challenge) = rows.get_mut(&address) else {
            return Ok(Attempt::NoChallenge);
        };
        challenge.attempts += 1;
        let attempts_left = max.saturating_sub(challenge.attempts);
        let answer = if challenge.code == code {
            Attempt::Signed(challenge.consent.clone())
        } else {
            Attempt::Wrong { attempts_left }
        };
        if matches!(answer, Attempt::Signed(_)) || attempts_left == 0 {
            rows.remove(&address);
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
}

/// The secrets, from a counter: every code and every token differs from the one before.
#[derive(Debug, Default)]
pub struct FakeSecrets {
    drawn: AtomicU64,
}

impl FakeSecrets {
    fn next(&self) -> u64 {
        self.drawn.fetch_add(1, Ordering::SeqCst) + 1
    }
}

impl SecretSource for FakeSecrets {
    fn code(&self) -> Result<Code, IdentityError> {
        Ok(Code::parse(&format!("{:06}", self.next() % 1_000_000)).expect("six digits are a code"))
    }

    fn refresh_token(&self) -> Result<RefreshToken, IdentityError> {
        Ok(RefreshToken::parse(&format!("{:043}", self.next()))
            .expect("43 digits are a refresh token"))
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
}

/// The issuer, whose token names its user and its session in clear.
#[derive(Debug, Default)]
pub struct FakeIssuer;

impl AccessTokenIssuer for FakeIssuer {
    fn issue(
        &self,
        user: UserId,
        session: SessionId,
        _role: Role,
        _entitlements: Entitlements,
        now: OffsetDateTime,
    ) -> Result<IssuedToken, IdentityError> {
        Ok(IssuedToken {
            token: format!("{user}/{session}"),
            expires_at: now + ACCESS_TOKEN_LIFETIME,
        })
    }
}

/// The queue of emails, which keeps each email it is handed. Its outage is a full queue.
#[derive(Debug, Default)]
pub struct FakeMailer {
    sent: Mutex<Vec<CodeEmail>>,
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
    fn enqueue(&self, email: CodeEmail) -> Result<(), IdentityError> {
        self.outage.check(IdentityError::SignInUnavailable)?;
        lock(&self.sent).push(email);
        Ok(())
    }
}

/// Every fake, wired together on one clock, and the use cases built from them.
#[derive(Debug)]
pub struct Fakes {
    pub clock: Arc<FixedClock>,
    pub catalog: Arc<FakeCatalog>,
    pub accounts: Arc<FakeAccounts>,
    pub sessions: Arc<FakeSessions>,
    pub challenges: Arc<FakeChallenges>,
    pub limits: Arc<FakeLimits>,
    pub secrets: Arc<FakeSecrets>,
    pub digester: Arc<FakeDigester>,
    pub issuer: Arc<FakeIssuer>,
    pub mailer: Arc<FakeMailer>,
}

impl Default for Fakes {
    /// The fakes at the Unix epoch, with `FIRST_CONSENT` published.
    fn default() -> Self {
        let clock = Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH));
        let catalog = Arc::new(FakeCatalog::new(clock.now()));
        let sessions = Arc::new(FakeSessions::default());
        Self {
            accounts: Arc::new(FakeAccounts {
                catalog: Arc::clone(&catalog),
                sessions: Arc::clone(&sessions),
                rows: Mutex::default(),
                outage: Outage::default(),
            }),
            challenges: Arc::new(FakeChallenges {
                clock: Arc::clone(&clock),
                rows: Mutex::default(),
                outage: Outage::default(),
            }),
            clock,
            catalog,
            sessions,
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
            accounts: self.accounts.clone(),
            issuer: self.issuer.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn refresh_session(&self) -> RefreshSession {
        RefreshSession {
            secrets: self.secrets.clone(),
            digester: self.digester.clone(),
            sessions: self.sessions.clone(),
            accounts: self.accounts.clone(),
            issuer: self.issuer.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn sign_out(&self) -> SignOut {
        SignOut {
            digester: self.digester.clone(),
            sessions: self.sessions.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_me(&self) -> GetMe {
        GetMe {
            accounts: self.accounts.clone(),
        }
    }

    pub fn accept_consent(&self) -> AcceptConsent {
        AcceptConsent {
            catalog: self.catalog.clone(),
            accounts: self.accounts.clone(),
            clock: self.clock.clone(),
        }
    }
}
