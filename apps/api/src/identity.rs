//! Identity's ports as `barras-api` wires them (BAR-14 spec §3; BAR-16 plan): Postgres keeps the
//! accounts, the sessions and the consent; Valkey the email codes' challenges, the nonces and the
//! sign-in limits; the crypto adapter draws the codes, the refresh tokens and the nonces, digests
//! them, signs the access tokens and verifies Apple's and Google's ID tokens; the email queue
//! takes the codes' emails.

use std::error::Error;
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_crypto::{AccessTokens, HmacKey, IdTokens, RingSecrets};
use barras_adapter_http::IdentityUseCases;
use barras_adapter_postgres::{AccountRepository, ConsentRepository, Pools, SessionRepository};
use barras_adapter_redis::{InvalidScope, Valkey, ValkeySignInLimits};
use barras_identity::application::{
    AcceptConsent, GetConsent, GetMe, IssueNonce, RefreshSession, RequestEmailCode,
    SignInWithProvider, SignOut, VerifyEmailCode,
};
use barras_identity::domain::account::Account;
use barras_identity::domain::ceremony::CeremonyId;
use barras_identity::domain::code::{Code, Guesses};
use barras_identity::domain::consent::{Consent, ConsentVersion};
use barras_identity::domain::digests::{AddressDigest, CodeDigest, NonceDigest, TokenHash};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::id_token::IdToken;
use barras_identity::domain::nonce::Nonce;
use barras_identity::domain::provider::Provider;
use barras_identity::domain::provider_identity::ProviderIdentity;
use barras_identity::domain::refresh_token::RefreshToken;
use barras_identity::domain::session::{SessionId, SessionLifetimes};
use barras_identity::domain::sign_in::IssuedToken;
use barras_identity::ports::{
    AccessTokenIssuer, AccountStore, Attempt, CodeChallenges, CodeMailer, ConsentCatalog, Digester,
    IdTokenVerifier, NonceStore, QueuePlace, Rotated, SecretSource, SessionStore, SignInLimits,
    SignedUpOrIn,
};
use barras_kernel::{Clock, Entitlements, Role, SystemClock, UserId};
use time::{Duration, OffsetDateTime};

/// Every port identity's use cases take, and the clock they read.
pub struct IdentityPorts {
    catalog: Arc<dyn ConsentCatalog>,
    accounts: Arc<dyn AccountStore>,
    sessions: Arc<dyn SessionStore>,
    challenges: Arc<dyn CodeChallenges>,
    nonces: Arc<dyn NonceStore>,
    limits: Arc<dyn SignInLimits>,
    secrets: Arc<dyn SecretSource>,
    digester: Arc<dyn Digester>,
    issuer: Arc<dyn AccessTokenIssuer>,
    id_tokens: Arc<dyn IdTokenVerifier>,
    mailer: Arc<dyn CodeMailer>,
    clock: Arc<dyn Clock>,
}

impl IdentityPorts {
    /// The ports on `pools` and `valkey`, signing with `tokens`, the same that verify the app's
    /// access tokens, verifying Apple's and Google's ID tokens with `id_tokens`, whose key sets
    /// the refresher loads, digesting under `hmac_key`, queueing the codes' emails on `mailer`, at
    /// the time `clock` gives. Nothing connects until a port is used.
    ///
    /// # Errors
    ///
    /// A sign-in limit whose scope the rate limiter refuses.
    pub fn wire(
        pools: &Pools,
        valkey: &Valkey,
        tokens: Arc<AccessTokens>,
        id_tokens: Arc<IdTokens>,
        hmac_key: HmacKey,
        mailer: Arc<dyn CodeMailer>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, InvalidScope> {
        let secrets = Arc::new(RingSecrets::new(hmac_key));
        Ok(Self {
            catalog: Arc::new(ConsentRepository::new(pools)),
            accounts: Arc::new(AccountRepository::new(pools)),
            sessions: Arc::new(SessionRepository::new(pools)),
            challenges: Arc::new(valkey.code_challenges()),
            nonces: Arc::new(valkey.nonces()),
            limits: Arc::new(ValkeySignInLimits::new(valkey)?),
            secrets: Arc::clone(&secrets) as Arc<dyn SecretSource>,
            digester: secrets,
            issuer: tokens,
            id_tokens,
            mailer,
            clock,
        })
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document (BAR-15 plan, R15): no store, no key, no key set and no queue.
    pub fn offline() -> Self {
        let unwired = Arc::new(Unwired);
        Self {
            catalog: Arc::clone(&unwired) as Arc<dyn ConsentCatalog>,
            accounts: Arc::clone(&unwired) as Arc<dyn AccountStore>,
            sessions: Arc::clone(&unwired) as Arc<dyn SessionStore>,
            challenges: Arc::clone(&unwired) as Arc<dyn CodeChallenges>,
            nonces: Arc::clone(&unwired) as Arc<dyn NonceStore>,
            limits: Arc::clone(&unwired) as Arc<dyn SignInLimits>,
            secrets: Arc::clone(&unwired) as Arc<dyn SecretSource>,
            digester: Arc::clone(&unwired) as Arc<dyn Digester>,
            issuer: Arc::clone(&unwired) as Arc<dyn AccessTokenIssuer>,
            id_tokens: Arc::clone(&unwired) as Arc<dyn IdTokenVerifier>,
            mailer: unwired,
            clock: Arc::new(SystemClock),
        }
    }

    /// The clock of the use cases, by which the app checks an access token's expiry too.
    pub(crate) fn clock(&self) -> Arc<dyn Clock> {
        Arc::clone(&self.clock)
    }

    /// The use cases of the identity routes, on these ports.
    pub(crate) fn use_cases(self) -> IdentityUseCases {
        IdentityUseCases {
            get_consent: GetConsent {
                catalog: Arc::clone(&self.catalog),
            },
            request_email_code: RequestEmailCode {
                catalog: Arc::clone(&self.catalog),
                limits: Arc::clone(&self.limits),
                digester: Arc::clone(&self.digester),
                secrets: Arc::clone(&self.secrets),
                challenges: Arc::clone(&self.challenges),
                mailer: self.mailer,
            },
            verify_email_code: VerifyEmailCode {
                limits: Arc::clone(&self.limits),
                catalog: Arc::clone(&self.catalog),
                secrets: Arc::clone(&self.secrets),
                digester: Arc::clone(&self.digester),
                challenges: self.challenges,
                accounts: Arc::clone(&self.accounts),
                issuer: Arc::clone(&self.issuer),
                clock: Arc::clone(&self.clock),
            },
            refresh_session: RefreshSession {
                secrets: Arc::clone(&self.secrets),
                digester: Arc::clone(&self.digester),
                sessions: Arc::clone(&self.sessions),
                issuer: Arc::clone(&self.issuer),
                clock: Arc::clone(&self.clock),
            },
            sign_out: SignOut {
                digester: Arc::clone(&self.digester),
                sessions: self.sessions,
                clock: Arc::clone(&self.clock),
            },
            get_me: GetMe {
                accounts: Arc::clone(&self.accounts),
            },
            issue_nonce: IssueNonce {
                limits: Arc::clone(&self.limits),
                secrets: Arc::clone(&self.secrets),
                digester: Arc::clone(&self.digester),
                nonces: Arc::clone(&self.nonces),
                clock: Arc::clone(&self.clock),
            },
            sign_in_with_provider: SignInWithProvider {
                limits: self.limits,
                catalog: Arc::clone(&self.catalog),
                secrets: self.secrets,
                digester: self.digester,
                verifier: self.id_tokens,
                nonces: self.nonces,
                accounts: Arc::clone(&self.accounts),
                issuer: self.issuer,
                clock: Arc::clone(&self.clock),
            },
            accept_consent: AcceptConsent {
                catalog: self.catalog,
                accounts: self.accounts,
                clock: self.clock,
            },
        }
    }
}

/// Every port of an app that serves nothing. The stores answer `IDENTITY_UNAVAILABLE`, as
/// Postgres down would; the challenges, the nonces, the limits and the queue
/// `SIGN_IN_UNAVAILABLE`, as Valkey down or a full queue would, and the ID tokens too, as a key
/// set not loaded yet would. Its digests are never kept: each use case that digests then calls
/// a port that refuses.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("identity is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

fn store_unavailable() -> IdentityError {
    IdentityError::Unavailable(Box::new(Unwired))
}

fn sign_in_unavailable() -> IdentityError {
    IdentityError::SignInUnavailable(Box::new(Unwired))
}

#[async_trait]
impl ConsentCatalog for Unwired {
    async fn current(&self) -> Result<Consent, IdentityError> {
        Err(store_unavailable())
    }
}

#[async_trait]
impl AccountStore for Unwired {
    async fn sign_up_or_in(
        &self,
        _email: &EmailAddress,
        _consent: &ConsentVersion,
        _token: TokenHash,
        _now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        Err(store_unavailable())
    }

    async fn sign_in_with_provider(
        &self,
        _identity: &ProviderIdentity,
        _consent: &ConsentVersion,
        _token: TokenHash,
        _now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        Err(store_unavailable())
    }

    async fn me(&self, _user: UserId) -> Result<Account, IdentityError> {
        Err(store_unavailable())
    }

    async fn accept(
        &self,
        _user: UserId,
        _consent: &ConsentVersion,
        _now: OffsetDateTime,
    ) -> Result<Account, IdentityError> {
        Err(store_unavailable())
    }
}

#[async_trait]
impl SessionStore for Unwired {
    async fn rotate(
        &self,
        _presented: TokenHash,
        _replacement: TokenHash,
        _now: OffsetDateTime,
        _lifetimes: SessionLifetimes,
    ) -> Result<Option<Rotated>, IdentityError> {
        Err(store_unavailable())
    }

    async fn end(&self, _token: TokenHash, _now: OffsetDateTime) -> Result<(), IdentityError> {
        Err(store_unavailable())
    }
}

#[async_trait]
impl CodeChallenges for Unwired {
    async fn store(
        &self,
        _address: AddressDigest,
        _code: CodeDigest,
        _consent: ConsentVersion,
        _lifetime: Duration,
    ) -> Result<(), IdentityError> {
        Err(sign_in_unavailable())
    }

    async fn attempt(
        &self,
        _address: AddressDigest,
        _code: CodeDigest,
        _guesses: Guesses,
    ) -> Result<Attempt, IdentityError> {
        Err(sign_in_unavailable())
    }
}

#[async_trait]
impl SignInLimits for Unwired {
    async fn code_request(
        &self,
        _peer: IpAddr,
        _address: &AddressDigest,
    ) -> Result<(), IdentityError> {
        Err(sign_in_unavailable())
    }

    async fn verify(&self, _peer: IpAddr) -> Result<(), IdentityError> {
        Err(sign_in_unavailable())
    }

    async fn sign_in(&self, _peer: IpAddr) -> Result<(), IdentityError> {
        Err(sign_in_unavailable())
    }
}

#[async_trait]
impl NonceStore for Unwired {
    async fn store(&self, _nonce: &NonceDigest, _lifetime: Duration) -> Result<(), IdentityError> {
        Err(sign_in_unavailable())
    }

    async fn consume(&self, _nonce: &NonceDigest) -> Result<bool, IdentityError> {
        Err(sign_in_unavailable())
    }
}

impl IdTokenVerifier for Unwired {
    fn verify(
        &self,
        _provider: Provider,
        _token: &IdToken,
        _nonce: &NonceDigest,
        _now: OffsetDateTime,
    ) -> Result<ProviderIdentity, IdentityError> {
        Err(sign_in_unavailable())
    }
}

impl SecretSource for Unwired {
    fn code(&self) -> Result<Code, IdentityError> {
        Err(store_unavailable())
    }

    fn refresh_token(&self) -> Result<RefreshToken, IdentityError> {
        Err(store_unavailable())
    }

    fn nonce(&self) -> Result<Nonce, IdentityError> {
        Err(store_unavailable())
    }

    fn ceremony(&self) -> Result<CeremonyId, IdentityError> {
        Err(store_unavailable())
    }
}

impl Digester for Unwired {
    fn address(&self, _address: &EmailAddress) -> AddressDigest {
        AddressDigest::from_bytes([0; 32])
    }

    fn code(&self, _address: &AddressDigest, _code: &Code) -> CodeDigest {
        CodeDigest::from_bytes([0; 32])
    }

    fn token(&self, _token: &RefreshToken) -> TokenHash {
        TokenHash::from_bytes([0; 32])
    }

    fn nonce(&self, _nonce: &Nonce) -> NonceDigest {
        NonceDigest::from_bytes([0; 32])
    }
}

impl AccessTokenIssuer for Unwired {
    fn issue(
        &self,
        _user: UserId,
        _session: SessionId,
        _role: Role,
        _entitlements: Entitlements,
        _signed_in_at: OffsetDateTime,
        _now: OffsetDateTime,
    ) -> Result<IssuedToken, IdentityError> {
        Err(store_unavailable())
    }
}

impl CodeMailer for Unwired {
    fn reserve(&self) -> Result<Box<dyn QueuePlace>, IdentityError> {
        Err(sign_in_unavailable())
    }
}

#[cfg(test)]
mod tests;
