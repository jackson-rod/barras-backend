//! The identity routes (BAR-14 spec §3.11; BAR-16 plan R4; BAR-95 plan R2; BAR-97 spec §3.19).
//! Each handler reads its body, calls one use case and writes its answer. A route lists the codes
//! its use case can return; on top of them, every route can answer `IDENTITY_UNAVAILABLE` when its
//! store is down.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, State};
use barras_identity::application::{
    AcceptConsent, CancelDeletion, CloseOtherSessions, CloseSession, GetConsent, GetMe, IssueNonce,
    ListConsents, ListPasskeys, ListSessions, RefreshSession, RegisterPasskey, RemovePasskey,
    RemovePasskeyInput, RequestDeletion, RequestDeletionInput, RequestEmailCode, SignInWithPasskey,
    SignInWithProvider, SignOut, StartPasskeyRegistration, StartPasskeyRegistrationInput,
    StartPasskeySignIn, VerifyEmailCode,
};
use barras_identity::domain::errors::IdentityError as E;
use barras_identity::domain::passkey::PasskeyId;
use barras_identity::domain::provider::Provider;
use barras_identity::domain::session::Asker;
use barras_kernel::{Permission, Principal, SessionId};
use utoipa_axum::routes;

use super::dto::{
    AcceptConsentBody, AcceptedConsents, AccountDeletion, CeremonyStarted, Consent,
    DeletionRequest, IssuedNonce, Me, PasskeyRegistered, PasskeySignInBody, Passkeys,
    ProviderSignInBody, RefreshTokenBody, RegisterPasskeyBody, RequestEmailCodeBody, Sessions,
    SessionsEnded, SignedIn, VerifyEmailCodeBody,
};
// The principal of a signed-in route, named apart from the answer of a sign-in.
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson};
use crate::router::{Access, ApiRouter};

/// The use cases the identity routes call, which the composition root builds.
pub struct IdentityUseCases {
    pub get_consent: GetConsent,
    pub request_email_code: RequestEmailCode,
    pub verify_email_code: VerifyEmailCode,
    pub refresh_session: RefreshSession,
    pub sign_out: SignOut,
    pub get_me: GetMe,
    pub issue_nonce: IssueNonce,
    pub sign_in_with_provider: SignInWithProvider,
    pub accept_consent: AcceptConsent,
    pub list_consents: ListConsents,
    pub start_passkey_registration: StartPasskeyRegistration,
    pub register_passkey: RegisterPasskey,
    pub start_passkey_sign_in: StartPasskeySignIn,
    pub sign_in_with_passkey: SignInWithPasskey,
    pub list_sessions: ListSessions,
    pub close_session: CloseSession,
    pub close_other_sessions: CloseOtherSessions,
    pub list_passkeys: ListPasskeys,
    pub remove_passkey: RemovePasskey,
    pub request_deletion: RequestDeletion,
    pub cancel_deletion: CancelDeletion,
}

type UseCases = State<Arc<IdentityUseCases>>;

/// The identity routes, over `use_cases`.
pub fn identity_routes(use_cases: IdentityUseCases) -> ApiRouter {
    ApiRouter::new()
        .route(routes!(get_consent), Access::public(), &[E::UNAVAILABLE])
        .route(
            routes!(request_email_code),
            Access::public(),
            &[
                ApiError::VALIDATION_FAILED,
                E::CONSENT_OUTDATED,
                E::RATE_LIMITED,
                E::SIGN_IN_UNAVAILABLE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(verify_email_code),
            Access::public(),
            &[
                ApiError::VALIDATION_FAILED,
                E::CODE_INVALID,
                E::CODE_EXPIRED,
                E::CONSENT_OUTDATED,
                E::RATE_LIMITED,
                E::SIGN_IN_UNAVAILABLE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(refresh_session),
            Access::public(),
            &[
                ApiError::VALIDATION_FAILED,
                E::SESSION_ENDED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(sign_out),
            Access::public(),
            &[ApiError::VALIDATION_FAILED, E::UNAVAILABLE],
        )
        .route(
            routes!(get_me),
            Access::to(Permission::AccountRead),
            &[E::SESSION_ENDED, E::UNAVAILABLE],
        )
        .route(
            routes!(accept_consent),
            Access::to(Permission::AccountWrite),
            &[
                ApiError::VALIDATION_FAILED,
                E::CONSENT_OUTDATED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(list_consents),
            Access::to(Permission::AccountRead),
            &[E::UNAVAILABLE],
        )
        .route(
            routes!(list_sessions),
            Access::to(Permission::AccountRead),
            &[E::UNAVAILABLE],
        )
        .route(
            routes!(close_session),
            Access::to(Permission::AccountWrite),
            &[E::SESSION_ENDED, E::SESSION_NOT_FOUND, E::UNAVAILABLE],
        )
        .route(
            routes!(close_other_sessions),
            Access::to(Permission::AccountWrite),
            &[E::SESSION_ENDED, E::UNAVAILABLE],
        )
        .route(
            routes!(list_passkeys),
            Access::to(Permission::AccountRead),
            &[E::UNAVAILABLE],
        )
        .route(
            routes!(remove_passkey),
            Access::to(Permission::AccountWrite),
            &[
                E::RECENT_SIGN_IN_REQUIRED,
                E::SESSION_ENDED,
                E::PASSKEY_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(request_deletion),
            Access::to(Permission::AccountWrite),
            &[
                ApiError::VALIDATION_FAILED,
                E::RECENT_SIGN_IN_REQUIRED,
                E::SESSION_ENDED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(cancel_deletion),
            Access::to(Permission::AccountWrite),
            &[E::SESSION_ENDED, E::UNAVAILABLE],
        )
        .route(
            routes!(issue_nonce),
            Access::public(),
            &[E::RATE_LIMITED, E::SIGN_IN_UNAVAILABLE, E::UNAVAILABLE],
        )
        .route(
            routes!(sign_in_with_apple),
            Access::public(),
            PROVIDER_SIGN_IN_CODES,
        )
        .route(
            routes!(sign_in_with_google),
            Access::public(),
            PROVIDER_SIGN_IN_CODES,
        )
        .route(
            routes!(start_passkey_registration),
            Access::to(Permission::AccountWrite),
            &[
                E::RECENT_SIGN_IN_REQUIRED,
                E::PASSKEY_LIMIT_REACHED,
                E::RATE_LIMITED,
                E::SIGN_IN_UNAVAILABLE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(register_passkey),
            Access::to(Permission::AccountWrite),
            &[
                ApiError::VALIDATION_FAILED,
                E::RECENT_SIGN_IN_REQUIRED,
                E::SESSION_ENDED,
                E::PASSKEY_INVALID,
                E::PASSKEY_ALREADY_REGISTERED,
                E::PASSKEY_LIMIT_REACHED,
                E::SIGN_IN_UNAVAILABLE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(start_passkey_sign_in),
            Access::public(),
            &[E::RATE_LIMITED, E::SIGN_IN_UNAVAILABLE, E::UNAVAILABLE],
        )
        .route(
            routes!(sign_in_with_passkey),
            Access::public(),
            &[
                ApiError::VALIDATION_FAILED,
                E::PASSKEY_INVALID,
                E::SIGN_IN_UNAVAILABLE,
                E::UNAVAILABLE,
            ],
        )
        .with_state(Arc::new(use_cases))
}

/// The codes of a sign-in with Apple or Google: its body, its token, the address the token
/// vouches for, the consent, the limit, Valkey or the key set not loaded, and Postgres (BAR-14
/// spec §3.11; BAR-16 plan R4).
const PROVIDER_SIGN_IN_CODES: &[&str] = &[
    ApiError::VALIDATION_FAILED,
    E::ID_TOKEN_INVALID,
    E::EMAIL_NOT_VERIFIED,
    E::CONSENT_OUTDATED,
    E::RATE_LIMITED,
    E::SIGN_IN_UNAVAILABLE,
    E::UNAVAILABLE,
];

/// The current version of the consent to the processing of personal data.
///
/// A person accepts it before a code is sent, and again when a new version is published.
#[utoipa::path(
    get,
    path = "/consent",
    tag = "identity",
    responses(
        (status = 200, description = "The current version", body = SuccessEnvelope<Consent>),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: the consent could not be read",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_consent(State(use_cases): UseCases) -> ApiResult<Consent> {
    let consent = use_cases.get_consent.execute().await?;
    Ok(ApiSuccess::ok("Consent read", consent.into()))
}

/// Sends a sign-in code to an address.
///
/// The code signs the person in, and signs them up when the address has no account yet. The
/// answer is the same whether or not the address has an account.
#[utoipa::path(
    post,
    path = "/auth/email/code",
    tag = "identity",
    request_body = RequestEmailCodeBody,
    responses(
        (status = 200, description = "A code is on its way", body = SuccessEnvelope<NoData>),
        (
            status = 409,
            description = "`CONSENT_OUTDATED`: the version accepted is not the current one",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 429,
            description = "`RATE_LIMITED`: too many codes asked for; `Retry-After` says when to try again",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SIGN_IN_UNAVAILABLE` or `IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn request_email_code(
    State(use_cases): UseCases,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    ValidatedJson(body): ValidatedJson<RequestEmailCodeBody>,
) -> ApiResult<NoData> {
    let input = body.into_input(client.ip())?;
    use_cases.request_email_code.execute(input).await?;
    Ok(ApiSuccess::ok("Code sent", NoData))
}

/// Signs in with the code sent to an address.
///
/// A right code signs the person in, creating their account on their first sign-in under the
/// consent they accepted when they asked for it.
#[utoipa::path(
    post,
    path = "/auth/email/verify",
    tag = "identity",
    request_body = VerifyEmailCodeBody,
    responses(
        (status = 200, description = "Signed in", body = SuccessEnvelope<SignedIn>),
        (
            status = 401,
            description = "`CODE_INVALID`: not the code sent; `CODE_EXPIRED`: no live code for the address",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`CONSENT_OUTDATED`: a new version was published since the code was sent",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 429,
            description = "`RATE_LIMITED`: too many tries; `Retry-After` says when to try again",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SIGN_IN_UNAVAILABLE` or `IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn verify_email_code(
    State(use_cases): UseCases,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    ValidatedJson(body): ValidatedJson<VerifyEmailCodeBody>,
) -> ApiResult<SignedIn> {
    let input = body.into_input(client.ip())?;
    let signed_in = use_cases.verify_email_code.execute(input).await?;
    Ok(ApiSuccess::ok("Signed in", signed_in.into()))
}

/// Gives a nonce for one sign-in with Apple or Google.
///
/// The app hands the provider the lower-case hex SHA-256 of the nonce, and sends the nonce
/// itself with the ID token the provider gives back. A nonce signs in once, within 10 minutes.
#[utoipa::path(
    post,
    path = "/auth/nonce",
    tag = "identity",
    responses(
        (status = 200, description = "A nonce, and when it expires", body = SuccessEnvelope<IssuedNonce>),
        (
            status = 429,
            description = "`RATE_LIMITED`: too many sign-ins tried; `Retry-After` says when to try again",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SIGN_IN_UNAVAILABLE` or `IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn issue_nonce(
    State(use_cases): UseCases,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
) -> ApiResult<IssuedNonce> {
    let issued = use_cases.issue_nonce.execute(client.ip()).await?;
    Ok(ApiSuccess::ok("Nonce issued", issued.into()))
}

/// Signs in with an ID token from Apple.
///
/// The token's subject signs its user in. A subject Barras does not know yet links the user who
/// holds the address Apple vouches for, or signs a new user up under the consent accepted.
#[utoipa::path(
    post,
    path = "/auth/apple",
    tag = "identity",
    request_body = ProviderSignInBody,
    responses(
        (status = 200, description = "Signed in", body = SuccessEnvelope<SignedIn>),
        (
            status = 401,
            description = "`ID_TOKEN_INVALID`: the token fails a check, or its nonce is not live",
            body = ErrorEnvelope,
        ),
        (
            status = 403,
            description = "`EMAIL_NOT_VERIFIED`: a new subject whose address Apple does not vouch for",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`CONSENT_OUTDATED`: the version accepted is not the current one",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 429,
            description = "`RATE_LIMITED`: too many sign-ins tried; `Retry-After` says when to try again",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SIGN_IN_UNAVAILABLE`, Apple's keys not loaded yet included, or `IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn sign_in_with_apple(
    State(use_cases): UseCases,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    ValidatedJson(body): ValidatedJson<ProviderSignInBody>,
) -> ApiResult<SignedIn> {
    sign_in_with(&use_cases, Provider::Apple, client, body).await
}

/// Signs in with an ID token from Google.
///
/// The token's subject signs its user in. A subject Barras does not know yet links the user who
/// holds the address Google vouches for, or signs a new user up under the consent accepted.
/// Google's word that an address is verified counts only for an `@gmail.com` address or a
/// Workspace account's.
#[utoipa::path(
    post,
    path = "/auth/google",
    tag = "identity",
    request_body = ProviderSignInBody,
    responses(
        (status = 200, description = "Signed in", body = SuccessEnvelope<SignedIn>),
        (
            status = 401,
            description = "`ID_TOKEN_INVALID`: the token fails a check, or its nonce is not live",
            body = ErrorEnvelope,
        ),
        (
            status = 403,
            description = "`EMAIL_NOT_VERIFIED`: a new subject whose address Google does not vouch for",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`CONSENT_OUTDATED`: the version accepted is not the current one",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 429,
            description = "`RATE_LIMITED`: too many sign-ins tried; `Retry-After` says when to try again",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SIGN_IN_UNAVAILABLE`, Google's keys not loaded yet included, or `IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn sign_in_with_google(
    State(use_cases): UseCases,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    ValidatedJson(body): ValidatedJson<ProviderSignInBody>,
) -> ApiResult<SignedIn> {
    sign_in_with(&use_cases, Provider::Google, client, body).await
}

/// The one body of the two providers' handlers, which differ in their documents alone.
async fn sign_in_with(
    use_cases: &IdentityUseCases,
    provider: Provider,
    client: SocketAddr,
    body: ProviderSignInBody,
) -> ApiResult<SignedIn> {
    let input = body.into_input(provider, client.ip())?;
    let signed_in = use_cases.sign_in_with_provider.execute(input).await?;
    Ok(ApiSuccess::ok("Signed in", signed_in.into()))
}

/// Exchanges a refresh token for the session's next tokens.
///
/// A refresh token works once. Presenting one that was already exchanged ends the session.
#[utoipa::path(
    post,
    path = "/auth/refresh",
    tag = "identity",
    request_body = RefreshTokenBody,
    responses(
        (status = 200, description = "The session's next tokens", body = SuccessEnvelope<SignedIn>),
        (
            status = 401,
            description = "`SESSION_ENDED`: the session ended, or the token was used already",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the token is missing or not a refresh token",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn refresh_session(
    State(use_cases): UseCases,
    ValidatedJson(body): ValidatedJson<RefreshTokenBody>,
) -> ApiResult<SignedIn> {
    let signed_in = use_cases
        .refresh_session
        .execute(body.into_token()?)
        .await?;
    Ok(ApiSuccess::ok("Session refreshed", signed_in.into()))
}

/// Ends the session of a refresh token.
///
/// The answer is the same whether or not the token belonged to a live session.
#[utoipa::path(
    post,
    path = "/auth/sign-out",
    tag = "identity",
    request_body = RefreshTokenBody,
    responses(
        (status = 200, description = "The session is over", body = SuccessEnvelope<NoData>),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the token is missing or not a refresh token",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn sign_out(
    State(use_cases): UseCases,
    ValidatedJson(body): ValidatedJson<RefreshTokenBody>,
) -> ApiResult<NoData> {
    use_cases.sign_out.execute(body.into_token()?).await?;
    Ok(ApiSuccess::ok("Signed out", NoData))
}

/// The signed-in user.
///
/// An access token may outlive its account by up to 15 minutes: the account that is gone answers
/// `SESSION_ENDED`, which sends the app to its sign-in screen.
#[utoipa::path(
    get,
    path = "/me",
    tag = "identity",
    responses(
        (status = 200, description = "The signed-in user", body = SuccessEnvelope<Me>),
        (
            status = 401,
            description = "`SESSION_ENDED`: the account is gone, so the app signs in again; `UNAUTHENTICATED` or `TOKEN_EXPIRED`: the access token is missing, not valid or expired",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_me(State(use_cases): UseCases, Bearer(principal): Bearer) -> ApiResult<Me> {
    let me = use_cases.get_me.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("User read", me.into()))
}

/// Accepts the current version of the consent.
#[utoipa::path(
    post,
    path = "/me/consent",
    tag = "identity",
    request_body = AcceptConsentBody,
    responses(
        (status = 200, description = "The user, with the version accepted", body = SuccessEnvelope<Me>),
        (
            status = 409,
            description = "`CONSENT_OUTDATED`: the version is not the current one",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the version is missing or not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn accept_consent(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<AcceptConsentBody>,
) -> ApiResult<Me> {
    let me = use_cases
        .accept_consent
        .execute(body.into_input(principal.user_id)?)
        .await?;
    Ok(ApiSuccess::ok("Consent accepted", me.into()))
}

/// The consents the signed-in person gave.
///
/// The last accepted first, each with the text of its own version. `current` marks the version a
/// person must accept today; when none is, `GET /api/v1/me` answers `consentCurrent` false.
#[utoipa::path(
    get,
    path = "/me/consents",
    tag = "identity",
    responses(
        (
            status = 200,
            description = "The versions the person accepted",
            body = SuccessEnvelope<AcceptedConsents>,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_consents(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<AcceptedConsents> {
    let consents = use_cases.list_consents.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Consents read", consents.into()))
}

/// The signed-in person's live sessions.
///
/// The last used first, at most 50: one per device that is signed in.
#[utoipa::path(
    get,
    path = "/me/sessions",
    tag = "identity",
    responses(
        (status = 200, description = "The person's live sessions", body = SuccessEnvelope<Sessions>),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_sessions(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Sessions> {
    let sessions = use_cases.list_sessions.execute(asker(&principal)).await?;
    Ok(ApiSuccess::ok("Sessions read", sessions.into()))
}

/// Closes one of the signed-in person's live sessions, the one that asks included.
///
/// Its refresh token is refused from then on. Its access token still reads until it expires,
/// within 15 minutes.
#[utoipa::path(
    delete,
    path = "/me/sessions/{sessionId}",
    tag = "identity",
    params(("sessionId" = String, Path, format = "uuid", description = "The session's id")),
    responses(
        (status = 200, description = "The session is closed", body = SuccessEnvelope<NoData>),
        (
            status = 401,
            description = "`SESSION_ENDED`: the session that asks has ended; `UNAUTHENTICATED` or `TOKEN_EXPIRED`: the access token is missing, not valid or expired",
            body = ErrorEnvelope,
        ),
        (
            status = 404,
            description = "`SESSION_NOT_FOUND`: the person has no live session of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn close_session(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    use_cases
        .close_session
        .execute(asker(&principal), SessionId::from_uuid(id))
        .await?;
    Ok(ApiSuccess::ok("Session closed", NoData))
}

/// Closes every live session of the signed-in person but the one that asks.
///
/// Those that the list leaves out, past its 50, are closed too.
#[utoipa::path(
    post,
    path = "/me/sessions/end-others",
    tag = "identity",
    responses(
        (status = 200, description = "How many sessions it closed", body = SuccessEnvelope<SessionsEnded>),
        (
            status = 401,
            description = "`SESSION_ENDED`: the session that asks has ended; `UNAUTHENTICATED` or `TOKEN_EXPIRED`: the access token is missing, not valid or expired",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn close_other_sessions(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<SessionsEnded> {
    let ended = use_cases
        .close_other_sessions
        .execute(asker(&principal))
        .await?;
    Ok(ApiSuccess::ok("Other sessions closed", ended.into()))
}

/// The signed-in person's passkeys.
///
/// The oldest first, at most 5.
#[utoipa::path(
    get,
    path = "/me/passkeys",
    tag = "identity",
    responses(
        (status = 200, description = "The person's passkeys", body = SuccessEnvelope<Passkeys>),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_passkeys(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Passkeys> {
    let passkeys = use_cases.list_passkeys.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Passkeys read", passkeys.into()))
}

/// Removes one of the signed-in person's passkeys, their only one included.
///
/// It signs nobody in from then on, and no session ends. The session that asks must have started
/// within the last 10 minutes, and must not have ended.
#[utoipa::path(
    delete,
    path = "/me/passkeys/{passkeyId}",
    tag = "identity",
    params(("passkeyId" = String, Path, format = "uuid", description = "The passkey's id")),
    responses(
        (status = 200, description = "The passkey is removed", body = SuccessEnvelope<NoData>),
        (
            status = 401,
            description = "`SESSION_ENDED`: the session that asks has ended; `UNAUTHENTICATED` or `TOKEN_EXPIRED`: the access token is missing, not valid or expired",
            body = ErrorEnvelope,
        ),
        (
            status = 403,
            description = "`RECENT_SIGN_IN_REQUIRED`: the session started more than 10 minutes ago; `PERMISSION_DENIED`: the user's role does not allow this",
            body = ErrorEnvelope,
        ),
        (
            status = 404,
            description = "`PASSKEY_NOT_FOUND`: the person holds no passkey of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn remove_passkey(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    let input = RemovePasskeyInput {
        asker: asker(&principal),
        signed_in_at: principal.signed_in_at,
        passkey: PasskeyId::from_uuid(id),
    };
    use_cases.remove_passkey.execute(input).await?;
    Ok(ApiSuccess::ok("Passkey removed", NoData))
}

/// Asks for the deletion of the signed-in person's account, 30 days or 24 hours later.
///
/// Every session of the person ends, the one that asks included, and an email warns them; nothing
/// else is deleted until the time is due. A second request replaces the first. The session that
/// asks must have started within the last 10 minutes, and must not have ended.
#[utoipa::path(
    post,
    path = "/me/deletion",
    tag = "identity",
    request_body = DeletionRequest,
    responses(
        (status = 200, description = "The deletion pending", body = SuccessEnvelope<AccountDeletion>),
        (
            status = 401,
            description = "`SESSION_ENDED`: the session that asks has ended, or the account is gone; `UNAUTHENTICATED` or `TOKEN_EXPIRED`: the access token is missing, not valid or expired",
            body = ErrorEnvelope,
        ),
        (
            status = 403,
            description = "`RECENT_SIGN_IN_REQUIRED`: the session started more than 10 minutes ago; `PERMISSION_DENIED`: the user's role does not allow this",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the timing is missing or not one of the accepted values",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn request_deletion(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<DeletionRequest>,
) -> ApiResult<AccountDeletion> {
    let input = RequestDeletionInput {
        asker: asker(&principal),
        signed_in_at: principal.signed_in_at,
        timing: body.timing(),
    };
    let deletion = use_cases.request_deletion.execute(input).await?;
    Ok(ApiSuccess::ok("Deletion requested", deletion.into()))
}

/// Keeps the signed-in person's account: cancels the deletion pending.
///
/// It answers the account with `deletionDueAt` at `null`, the same when no deletion was pending.
/// The session that asks must not have ended.
#[utoipa::path(
    delete,
    path = "/me/deletion",
    tag = "identity",
    responses(
        (status = 200, description = "The user, with no deletion pending", body = SuccessEnvelope<Me>),
        (
            status = 401,
            description = "`SESSION_ENDED`: the session that asks has ended, or the account is gone; `UNAUTHENTICATED` or `TOKEN_EXPIRED`: the access token is missing, not valid or expired",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn cancel_deletion(State(use_cases): UseCases, Bearer(principal): Bearer) -> ApiResult<Me> {
    let me = use_cases.cancel_deletion.execute(asker(&principal)).await?;
    Ok(ApiSuccess::ok("Deletion cancelled", me.into()))
}

/// Who asks, as the access token names them: the person and the session it was issued in.
fn asker(principal: &Principal) -> Asker {
    Asker {
        user: principal.user_id,
        session: principal.session_id,
    }
}

/// Starts the registration of a passkey for the signed-in user.
///
/// The session must have started within the last 10 minutes, so that a stolen access token alone
/// adds no passkey. The options exclude the user's passkeys; the answer is due within 5 minutes.
/// A user holds at most 5 passkeys.
#[utoipa::path(
    post,
    path = "/auth/passkeys/registration/options",
    tag = "identity",
    responses(
        (status = 200, description = "The ceremony started", body = SuccessEnvelope<CeremonyStarted>),
        (
            status = 403,
            description = "`RECENT_SIGN_IN_REQUIRED`: the session started more than 10 minutes ago; `PERMISSION_DENIED`: the user's role does not allow this",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`PASSKEY_LIMIT_REACHED`: the user holds 5 passkeys",
            body = ErrorEnvelope,
        ),
        (
            status = 429,
            description = "`RATE_LIMITED`: too many tries; `Retry-After` says when to try again",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SIGN_IN_UNAVAILABLE` or `IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn start_passkey_registration(
    State(use_cases): UseCases,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    Bearer(principal): Bearer,
) -> ApiResult<CeremonyStarted> {
    let started = use_cases
        .start_passkey_registration
        .execute(StartPasskeyRegistrationInput {
            user: principal.user_id,
            signed_in_at: principal.signed_in_at,
            peer: client.ip(),
        })
        .await?;
    Ok(ApiSuccess::ok("Ceremony started", started.try_into()?))
}

/// Registers the passkey the platform made for a registration's ceremony.
///
/// The ceremony is spent once the server reads it, whatever the answer, and must be the signed-in
/// user's. The session must have started within the last 10 minutes, and must not have ended. An
/// email tells the person that a passkey was added.
#[utoipa::path(
    post,
    path = "/auth/passkeys/registration",
    tag = "identity",
    request_body = RegisterPasskeyBody,
    responses(
        (status = 200, description = "The passkey registered", body = SuccessEnvelope<PasskeyRegistered>),
        (
            status = 401,
            description = "`PASSKEY_INVALID`: no live ceremony of the user, or an answer the server refuses; `SESSION_ENDED`: the session that asks has ended; `UNAUTHENTICATED` or `TOKEN_EXPIRED`: the access token is missing, not valid or expired",
            body = ErrorEnvelope,
        ),
        (
            status = 403,
            description = "`RECENT_SIGN_IN_REQUIRED`: the session started more than 10 minutes ago; `PERMISSION_DENIED`: the user's role does not allow this",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`PASSKEY_ALREADY_REGISTERED`: the credential is registered already; `PASSKEY_LIMIT_REACHED`: the user holds 5 passkeys",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SIGN_IN_UNAVAILABLE` or `IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn register_passkey(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<RegisterPasskeyBody>,
) -> ApiResult<PasskeyRegistered> {
    let input = body.into_input(asker(&principal), principal.signed_in_at)?;
    let registered = use_cases.register_passkey.execute(input).await?;
    Ok(ApiSuccess::ok("Passkey registered", registered.into()))
}

/// Starts a sign-in with a passkey.
///
/// The options name no user: the platform offers the passkeys it holds for the app's domain. The
/// answer is due within 5 minutes.
#[utoipa::path(
    post,
    path = "/auth/passkeys/sign-in/options",
    tag = "identity",
    responses(
        (status = 200, description = "The ceremony started", body = SuccessEnvelope<CeremonyStarted>),
        (
            status = 429,
            description = "`RATE_LIMITED`: too many tries; `Retry-After` says when to try again",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SIGN_IN_UNAVAILABLE` or `IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn start_passkey_sign_in(
    State(use_cases): UseCases,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
) -> ApiResult<CeremonyStarted> {
    let started = use_cases.start_passkey_sign_in.execute(client.ip()).await?;
    Ok(ApiSuccess::ok("Ceremony started", started.try_into()?))
}

/// Signs in with a passkey.
///
/// The ceremony is spent whatever the answer. A passkey signs in to the account it was registered
/// for, which exists already: no consent is recorded, and `newUser` is false.
#[utoipa::path(
    post,
    path = "/auth/passkeys/sign-in",
    tag = "identity",
    request_body = PasskeySignInBody,
    responses(
        (status = 200, description = "Signed in", body = SuccessEnvelope<SignedIn>),
        (
            status = 401,
            description = "`PASSKEY_INVALID`: no live ceremony, no such passkey, or an answer the server refuses",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SIGN_IN_UNAVAILABLE` or `IDENTITY_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn sign_in_with_passkey(
    State(use_cases): UseCases,
    ValidatedJson(body): ValidatedJson<PasskeySignInBody>,
) -> ApiResult<SignedIn> {
    let signed_in = use_cases
        .sign_in_with_passkey
        .execute(body.into_input()?)
        .await?;
    Ok(ApiSuccess::ok("Signed in", signed_in.into()))
}
