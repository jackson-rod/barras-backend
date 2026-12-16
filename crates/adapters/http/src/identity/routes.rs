//! The identity routes (BAR-14 spec §3.11; BAR-16 plan R4). Each handler reads its body, calls one
//! use case and writes its answer. A route lists the codes its use case can return; on top of them,
//! every route can answer `IDENTITY_UNAVAILABLE` when its store is down.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, State};
use barras_identity::application::{
    AcceptConsent, GetConsent, GetMe, IssueNonce, RefreshSession, RequestEmailCode,
    SignInWithProvider, SignOut, VerifyEmailCode,
};
use barras_identity::domain::errors::IdentityError as E;
use barras_identity::domain::provider::Provider;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::dto::{
    AcceptConsentBody, Consent, IssuedNonce, Me, ProviderSignInBody, RefreshTokenBody,
    RequestEmailCodeBody, SignedIn, VerifyEmailCodeBody,
};
// The principal of a signed-in route, named apart from the answer of a sign-in.
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::ValidatedJson;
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
            &[E::UNAVAILABLE],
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
#[utoipa::path(
    get,
    path = "/me",
    tag = "identity",
    responses(
        (status = 200, description = "The signed-in user", body = SuccessEnvelope<Me>),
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
