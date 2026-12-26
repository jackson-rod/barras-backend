//! Identity's ports as `barras-api` wires them (BAR-14 spec §3; BAR-16 plan; BAR-95 plan): Postgres
//! keeps the accounts, the sessions, the consent and the passkeys; Valkey the email codes'
//! challenges, the nonces, the passkeys' ceremonies and the sign-in limits; the crypto adapter
//! draws the codes, the refresh tokens, the nonces and the ceremonies' ids, digests them, signs
//! the access tokens, verifies Apple's and Google's ID tokens and verifies the passkeys; the email
//! queue takes the emails; the log keeps the trail of the deletions; the log and a count keep that
//! of the security events.

use std::error::Error;
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_crypto::{
    AccessTokens, HmacKey, IdTokens, Passkeys, RelyingParty, RetentionDigests, RingSecrets,
};
use barras_adapter_http::IdentityUseCases;
use barras_adapter_postgres::{
    AccountRepository, ConsentRepository, DeletionRepository, PasskeyRepository, Pools,
    SessionRepository,
};
use barras_adapter_redis::{InvalidScope, Valkey, ValkeySignInLimits};
use barras_bootstrap::with_sources;
use barras_identity::application::{
    AcceptConsent, CancelDeletion, CloseOtherSessions, CloseSession, GetConsent, GetMe, IssueNonce,
    ListConsents, ListPasskeys, ListSessions, RefreshSession, RegisterPasskey, RemovePasskey,
    RequestDeletion, RequestEmailCode, SetAccountDetails, SignInWithPasskey, SignInWithProvider,
    SignOut, StartPasskeyRegistration, StartPasskeySignIn, VerifyEmailCode,
};
use barras_identity::domain::account::Account;
use barras_identity::domain::ceremony::{Ceremony, CeremonyId, PasskeyState};
use barras_identity::domain::code::{Code, Guesses};
use barras_identity::domain::consent::{AcceptedConsent, Consent, ConsentVersion};
use barras_identity::domain::device_name::DeviceName;
use barras_identity::domain::digests::{
    AddressDigest, CodeDigest, NonceDigest, RetentionDigest, TokenHash,
};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::id_token::IdToken;
use barras_identity::domain::nonce::Nonce;
use barras_identity::domain::passkey::{
    CredentialId, HeldPasskey, NewPasskey, PasskeyId, PasskeyOptions, PasskeyRecord, Registration,
    RegistrationAnswer, RegistrationContext, SignInAnswer, StoredPasskey,
};
use barras_identity::domain::provider::Provider;
use barras_identity::domain::provider_identity::ProviderIdentity;
use barras_identity::domain::refresh_token::RefreshToken;
use barras_identity::domain::session::{Asker, LiveSession, NewSession, SessionLifetimes};
use barras_identity::domain::sign_in::IssuedToken;
use barras_identity::ports::{
    AccessTokenIssuer, AccountStore, Attempt, CeremonyStore, CodeChallenges, ConsentCatalog,
    DeletionStore, DeletionTrail, Digester, IdTokenVerifier, IdentityMailer, NonceStore,
    PasskeyCheck, PasskeyStore, PasskeyVerifier, Plans, QueuePlace, Refreshed, Requested,
    RetainedProof, RetentionDigester, SecretSource, SecurityEvents, SessionStore, SignInLimits,
    SignedUpOrIn,
};
use barras_kernel::{
    AppError, Clock, Entitlements, PersonName, PhoneNumber, Role, SessionId, SystemClock, UserId,
};
use time::{Duration, OffsetDateTime};

use crate::deletion_trail::LoggedDeletions;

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
    mailer: Arc<dyn IdentityMailer>,
    ceremonies: Arc<dyn CeremonyStore>,
    passkeys: Arc<dyn PasskeyStore>,
    passkey_verifier: Arc<dyn PasskeyVerifier>,
    deletions: Arc<dyn DeletionStore>,
    retention: Arc<dyn RetentionDigester>,
    deletion_trail: Arc<dyn DeletionTrail>,
    security_events: Arc<dyn SecurityEvents>,
    plans: Arc<dyn Plans>,
    clock: Arc<dyn Clock>,
}

/// What identity's ports of the crypto adapter are built on.
pub struct IdentityCrypto {
    /// Signs the access tokens: the same keys verify the app's.
    pub tokens: Arc<AccessTokens>,
    /// Verifies Apple's and Google's ID tokens, whose key sets the refresher loads.
    pub id_tokens: Arc<IdTokens>,
    /// The key of the digests of the addresses, the codes, the refresh tokens and the nonces.
    pub hmac_key: HmacKey,
    /// The key of the digests kept of a deleted account's address (BAR-112 plan S9).
    pub retention_key: HmacKey,
    /// The relying party whose passkeys are verified.
    pub relying_party: RelyingParty,
}

impl IdentityPorts {
    /// The ports on `pools`, `valkey` and `crypto`, queueing the emails on `mailer` and telling
    /// the security events to `security_events`, at the time `clock` gives. Nothing connects until
    /// a port is used.
    ///
    /// # Errors
    ///
    /// A sign-in limit whose scope the rate limiter refuses.
    pub fn wire(
        pools: &Pools,
        valkey: &Valkey,
        crypto: IdentityCrypto,
        mailer: Arc<dyn IdentityMailer>,
        security_events: Arc<dyn SecurityEvents>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, InvalidScope> {
        let secrets = Arc::new(RingSecrets::new(crypto.hmac_key));
        Ok(Self {
            catalog: Arc::new(ConsentRepository::new(pools)),
            accounts: Arc::new(AccountRepository::new(pools)),
            sessions: Arc::new(SessionRepository::new(pools)),
            challenges: Arc::new(valkey.code_challenges()),
            nonces: Arc::new(valkey.nonces()),
            limits: Arc::new(ValkeySignInLimits::new(valkey)?),
            secrets: Arc::clone(&secrets) as Arc<dyn SecretSource>,
            digester: secrets,
            issuer: crypto.tokens,
            id_tokens: crypto.id_tokens,
            mailer,
            ceremonies: Arc::new(valkey.ceremonies()),
            passkeys: Arc::new(PasskeyRepository::new(pools)),
            passkey_verifier: Arc::new(Passkeys::new(crypto.relying_party)),
            deletions: Arc::new(DeletionRepository::new(pools)),
            retention: Arc::new(RetentionDigests::new(crypto.retention_key)),
            deletion_trail: Arc::new(LoggedDeletions),
            security_events,
            plans: Arc::new(EverybodyOnLite),
            clock,
        })
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document (BAR-15 plan, R15): no store, no key, no key set, no queue and no relying
    /// party. The security events still go to `security_events`, whose count the app's metrics
    /// serve from zero.
    pub fn offline(security_events: Arc<dyn SecurityEvents>) -> Self {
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
            mailer: Arc::clone(&unwired) as Arc<dyn IdentityMailer>,
            ceremonies: Arc::clone(&unwired) as Arc<dyn CeremonyStore>,
            passkeys: Arc::clone(&unwired) as Arc<dyn PasskeyStore>,
            passkey_verifier: Arc::clone(&unwired) as Arc<dyn PasskeyVerifier>,
            deletions: Arc::clone(&unwired) as Arc<dyn DeletionStore>,
            retention: Arc::clone(&unwired) as Arc<dyn RetentionDigester>,
            plans: unwired,
            deletion_trail: Arc::new(LoggedDeletions),
            security_events,
            clock: Arc::new(SystemClock),
        }
    }

    /// The clock of the use cases, by which the app checks an access token's expiry too.
    pub(crate) fn clock(&self) -> Arc<dyn Clock> {
        Arc::clone(&self.clock)
    }

    /// The use case that keeps a person's name and phone number on their account, on these ports'
    /// accounts: settings' bridge calls it when the onboarding saves the name (BAR-19 plan S8, S13).
    /// Taken before `use_cases` consumes the ports.
    pub fn set_account_details(&self) -> SetAccountDetails {
        SetAccountDetails {
            accounts: Arc::clone(&self.accounts),
        }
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
                mailer: Arc::clone(&self.mailer),
            },
            verify_email_code: VerifyEmailCode {
                limits: Arc::clone(&self.limits),
                catalog: Arc::clone(&self.catalog),
                secrets: Arc::clone(&self.secrets),
                digester: Arc::clone(&self.digester),
                challenges: self.challenges,
                accounts: Arc::clone(&self.accounts),
                plans: Arc::clone(&self.plans),
                issuer: Arc::clone(&self.issuer),
                clock: Arc::clone(&self.clock),
            },
            refresh_session: RefreshSession {
                secrets: Arc::clone(&self.secrets),
                digester: Arc::clone(&self.digester),
                sessions: Arc::clone(&self.sessions),
                plans: Arc::clone(&self.plans),
                issuer: Arc::clone(&self.issuer),
                events: Arc::clone(&self.security_events),
                clock: Arc::clone(&self.clock),
            },
            sign_out: SignOut {
                digester: Arc::clone(&self.digester),
                sessions: Arc::clone(&self.sessions),
                clock: Arc::clone(&self.clock),
            },
            list_sessions: ListSessions {
                sessions: Arc::clone(&self.sessions),
                clock: Arc::clone(&self.clock),
            },
            close_session: CloseSession {
                sessions: Arc::clone(&self.sessions),
                clock: Arc::clone(&self.clock),
            },
            close_other_sessions: CloseOtherSessions {
                sessions: self.sessions,
                clock: Arc::clone(&self.clock),
            },
            get_me: GetMe {
                accounts: Arc::clone(&self.accounts),
                plans: Arc::clone(&self.plans),
                clock: Arc::clone(&self.clock),
            },
            list_consents: ListConsents {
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
                limits: Arc::clone(&self.limits),
                catalog: Arc::clone(&self.catalog),
                secrets: Arc::clone(&self.secrets),
                digester: Arc::clone(&self.digester),
                verifier: self.id_tokens,
                nonces: self.nonces,
                accounts: Arc::clone(&self.accounts),
                plans: Arc::clone(&self.plans),
                issuer: Arc::clone(&self.issuer),
                clock: Arc::clone(&self.clock),
            },
            start_passkey_registration: StartPasskeyRegistration {
                limits: Arc::clone(&self.limits),
                passkeys: Arc::clone(&self.passkeys),
                secrets: Arc::clone(&self.secrets),
                verifier: Arc::clone(&self.passkey_verifier),
                ceremonies: Arc::clone(&self.ceremonies),
                clock: Arc::clone(&self.clock),
            },
            register_passkey: RegisterPasskey {
                ceremonies: Arc::clone(&self.ceremonies),
                passkeys: Arc::clone(&self.passkeys),
                verifier: Arc::clone(&self.passkey_verifier),
                mailer: self.mailer,
                clock: Arc::clone(&self.clock),
            },
            list_passkeys: ListPasskeys {
                passkeys: Arc::clone(&self.passkeys),
            },
            remove_passkey: RemovePasskey {
                passkeys: Arc::clone(&self.passkeys),
                trail: Arc::clone(&self.deletion_trail),
                clock: Arc::clone(&self.clock),
            },
            request_deletion: RequestDeletion {
                accounts: Arc::clone(&self.accounts),
                retention: self.retention,
                deletions: Arc::clone(&self.deletions),
                trail: Arc::clone(&self.deletion_trail),
                clock: Arc::clone(&self.clock),
            },
            cancel_deletion: CancelDeletion {
                deletions: self.deletions,
                accounts: Arc::clone(&self.accounts),
                plans: Arc::clone(&self.plans),
                trail: self.deletion_trail,
                clock: Arc::clone(&self.clock),
            },
            start_passkey_sign_in: StartPasskeySignIn {
                limits: self.limits,
                secrets: Arc::clone(&self.secrets),
                verifier: Arc::clone(&self.passkey_verifier),
                ceremonies: Arc::clone(&self.ceremonies),
            },
            sign_in_with_passkey: SignInWithPasskey {
                secrets: self.secrets,
                digester: self.digester,
                ceremonies: self.ceremonies,
                passkeys: self.passkeys,
                verifier: self.passkey_verifier,
                plans: Arc::clone(&self.plans),
                issuer: self.issuer,
                events: self.security_events,
                clock: Arc::clone(&self.clock),
            },
            accept_consent: AcceptConsent {
                catalog: self.catalog,
                accounts: self.accounts,
                plans: self.plans,
                clock: self.clock,
            },
        }
    }
}

/// Identity's `Plans` until Pro is sold: the wiring of billing takes its place (BAR-54 plan, task 6).
struct EverybodyOnLite;

#[async_trait]
impl Plans for EverybodyOnLite {
    async fn of(&self, _user: UserId) -> Result<Entitlements, IdentityError> {
        Ok(Entitlements::lite())
    }

    fn report_unread(&self, error: &IdentityError) {
        warn_plan_unread(error);
    }
}

/// The line of a sign-in or a refresh that went on with Lite (BAR-54 plan R2). It says why, and
/// never whose plan it was.
fn warn_plan_unread(error: &IdentityError) {
    tracing::warn!(
        code = error.code(),
        error = %with_sources(error),
        "a plan could not be read: the session went on with Lite"
    );
}

/// Every port of an app that serves nothing. The stores answer `IDENTITY_UNAVAILABLE`, as
/// Postgres down would, and the passkeys' verifier too, as one without a relying party; the
/// challenges, the nonces, the ceremonies, the limits and the queue `SIGN_IN_UNAVAILABLE`, as
/// Valkey down or a full queue would, and the ID tokens too, as a key set not loaded yet would;
/// the deletions `IDENTITY_UNAVAILABLE` too. Its digests, the retention digest included, are
/// never kept: each use case that digests then calls a port that refuses.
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
impl Plans for Unwired {
    async fn of(&self, _user: UserId) -> Result<Entitlements, IdentityError> {
        Err(store_unavailable())
    }

    fn report_unread(&self, error: &IdentityError) {
        warn_plan_unread(error);
    }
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
        _session: NewSession,
        _now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        Err(store_unavailable())
    }

    async fn sign_in_with_provider(
        &self,
        _identity: &ProviderIdentity,
        _consent: &ConsentVersion,
        _session: NewSession,
        _now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        Err(store_unavailable())
    }

    async fn me(&self, _user: UserId) -> Result<Account, IdentityError> {
        Err(store_unavailable())
    }

    async fn set_details(
        &self,
        _user: UserId,
        _name: &PersonName,
        _phone: Option<&PhoneNumber>,
    ) -> Result<(), IdentityError> {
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

    async fn consents(&self, _user: UserId) -> Result<Vec<AcceptedConsent>, IdentityError> {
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
    ) -> Result<Refreshed, IdentityError> {
        Err(store_unavailable())
    }

    async fn end(&self, _token: TokenHash, _now: OffsetDateTime) -> Result<(), IdentityError> {
        Err(store_unavailable())
    }

    async fn live(
        &self,
        _user: UserId,
        _now: OffsetDateTime,
        _lifetimes: SessionLifetimes,
    ) -> Result<Vec<LiveSession>, IdentityError> {
        Err(store_unavailable())
    }

    async fn close(
        &self,
        _asker: Asker,
        _session: SessionId,
        _now: OffsetDateTime,
        _lifetimes: SessionLifetimes,
    ) -> Result<(), IdentityError> {
        Err(store_unavailable())
    }

    async fn close_others(
        &self,
        _asker: Asker,
        _now: OffsetDateTime,
        _lifetimes: SessionLifetimes,
    ) -> Result<u64, IdentityError> {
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

#[async_trait]
impl CeremonyStore for Unwired {
    async fn store(
        &self,
        _id: &CeremonyId,
        _ceremony: &Ceremony,
        _lifetime: Duration,
    ) -> Result<(), IdentityError> {
        Err(sign_in_unavailable())
    }

    async fn take(&self, _id: &CeremonyId) -> Result<Option<Ceremony>, IdentityError> {
        Err(sign_in_unavailable())
    }
}

#[async_trait]
impl PasskeyStore for Unwired {
    async fn registration_context(
        &self,
        _user: UserId,
    ) -> Result<RegistrationContext, IdentityError> {
        Err(store_unavailable())
    }

    async fn find(
        &self,
        _credential: &CredentialId,
    ) -> Result<Option<StoredPasskey>, IdentityError> {
        Err(store_unavailable())
    }

    async fn held(&self, _user: UserId) -> Result<Vec<HeldPasskey>, IdentityError> {
        Err(store_unavailable())
    }

    async fn register(
        &self,
        _asker: Asker,
        _passkey: &NewPasskey,
        _device_name: Option<&DeviceName>,
        _now: OffsetDateTime,
        _lifetimes: SessionLifetimes,
    ) -> Result<Registration, IdentityError> {
        Err(store_unavailable())
    }

    async fn remove(
        &self,
        _asker: Asker,
        _passkey: PasskeyId,
        _now: OffsetDateTime,
        _lifetimes: SessionLifetimes,
    ) -> Result<(), IdentityError> {
        Err(store_unavailable())
    }

    async fn sign_in(
        &self,
        _passkey: &StoredPasskey,
        _record: Option<&PasskeyRecord>,
        _session: NewSession,
        _now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        Err(store_unavailable())
    }
}

impl PasskeyVerifier for Unwired {
    fn start_registration(
        &self,
        _user: UserId,
        _email: &EmailAddress,
        _exclude: &[CredentialId],
    ) -> Result<(PasskeyOptions, PasskeyState), IdentityError> {
        Err(store_unavailable())
    }

    fn finish_registration(
        &self,
        _answer: &RegistrationAnswer,
        _state: &PasskeyState,
    ) -> Result<NewPasskey, IdentityError> {
        Err(store_unavailable())
    }

    fn start_sign_in(&self) -> Result<(PasskeyOptions, PasskeyState), IdentityError> {
        Err(store_unavailable())
    }

    fn finish_sign_in(
        &self,
        _answer: &SignInAnswer,
        _state: &PasskeyState,
        _record: &PasskeyRecord,
    ) -> Result<PasskeyCheck, IdentityError> {
        Err(store_unavailable())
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

impl IdentityMailer for Unwired {
    fn reserve(&self) -> Result<Box<dyn QueuePlace>, IdentityError> {
        Err(sign_in_unavailable())
    }
}

#[async_trait]
impl DeletionStore for Unwired {
    async fn request(
        &self,
        _asker: Asker,
        _digest: RetentionDigest,
        _due_at: OffsetDateTime,
        _now: OffsetDateTime,
        _lifetimes: SessionLifetimes,
    ) -> Result<Requested, IdentityError> {
        Err(store_unavailable())
    }

    async fn cancel(
        &self,
        _asker: Asker,
        _now: OffsetDateTime,
        _lifetimes: SessionLifetimes,
    ) -> Result<bool, IdentityError> {
        Err(store_unavailable())
    }

    async fn retained(
        &self,
        _digest: &RetentionDigest,
    ) -> Result<Vec<RetainedProof>, IdentityError> {
        Err(store_unavailable())
    }
}

impl RetentionDigester for Unwired {
    fn address(&self, _address: &EmailAddress) -> RetentionDigest {
        RetentionDigest::from_bytes([0; 32])
    }
}

#[cfg(test)]
mod tests;
