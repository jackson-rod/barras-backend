//! The signed-in routes: a route whose `Access` is not public answers 401 with
//! `WWW-Authenticate: Bearer` to a request that carries no accepted bearer token, before its
//! handler or any of its extractors runs, and its operation lists the two codes of a refused
//! token and documents the 401. `SignedIn` hands a handler the principal of the request's
//! token, on any route.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use barras_kernel::{
    AccessTokenVerifier, AuthError, Entitlements, FixedClock, FixedTokens, Principal, Role, UserId,
};
use garde::Validate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt;
use utoipa::ToSchema;
use utoipa::openapi::path::HttpMethod;
use utoipa::openapi::{OpenApi, RefOr};
use utoipa_axum::routes;

use super::support::{assert_error, fixture_metrics};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{
    Access, ApiError, ApiResult, ApiRouter, ApiSuccess, ErrorEnvelope, HttpApp, SignedIn,
    SuccessEnvelope, ValidatedJson, metadata_problems,
};

/// The one token the verifier accepts.
const TOKEN: &str = "token-of-the-fixture";

/// The codes of a refused token.
const UNAUTHENTICATED: &str = "UNAUTHENTICATED";
const TOKEN_EXPIRED: &str = "TOKEN_EXPIRED";

/// What the signed-in routes answer with the user their token belongs to.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct Owner {
    user_id: String,
}

/// What the vault takes.
#[derive(Debug, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
struct Deposit {
    #[garde(range(min = 1))]
    amount: u32,
}

/// What the vault answers.
#[derive(Serialize, ToSchema)]
struct Receipt {
    amount: u32,
}

/// Deposit in the vault. The handler never asks who: the route's access alone keeps it
/// signed in.
#[utoipa::path(
    post,
    path = "/vault",
    tag = "fixtures",
    request_body = Deposit,
    responses(
        (status = 200, description = "Deposited", body = SuccessEnvelope<Receipt>),
        (status = 422, description = "Not a deposit", body = ErrorEnvelope),
    ),
)]
async fn deposit(ValidatedJson(deposit): ValidatedJson<Deposit>) -> ApiResult<Receipt> {
    let receipt = Receipt {
        amount: deposit.amount,
    };
    Ok(ApiSuccess::ok("Deposited", receipt))
}

/// Read who the token belongs to, on a signed-in route.
#[utoipa::path(
    get,
    path = "/owner",
    tag = "fixtures",
    responses((status = 200, description = "The owner", body = SuccessEnvelope<Owner>)),
)]
async fn read_owner(SignedIn(principal): SignedIn) -> ApiResult<Owner> {
    owner_of(principal)
}

/// Read who the token belongs to, on a public route, where `SignedIn` checks the token
/// itself.
#[utoipa::path(
    get,
    path = "/whoami",
    tag = "fixtures",
    responses(
        (status = 200, description = "The owner", body = SuccessEnvelope<Owner>),
        (status = 401, description = "No accepted token", body = ErrorEnvelope),
    ),
)]
async fn whoami(SignedIn(principal): SignedIn) -> ApiResult<Owner> {
    owner_of(principal)
}

fn owner_of(principal: Principal) -> ApiResult<Owner> {
    let owner = Owner {
        user_id: principal.user_id.to_string(),
    };
    Ok(ApiSuccess::ok("Owner read", owner))
}

/// A verifier that counts the tokens it is asked about and hands each to `FixedTokens`.
struct Counting {
    tokens: FixedTokens,
    calls: Arc<AtomicUsize>,
}

impl AccessTokenVerifier for Counting {
    fn verify(&self, token: &str, now: OffsetDateTime) -> Result<Principal, AuthError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.tokens.verify(token, now)
    }
}

/// The instant the fixture clock starts at: long past, so that a guard that read the real
/// time instead of the clock it was given would find [`TOKEN`] expired.
fn start() -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + Duration::days(20_000)
}

/// How long after [`start`] [`TOKEN`] expires.
const LIFETIME: Duration = Duration::minutes(15);

fn routes() -> ApiRouter {
    ApiRouter::new()
        .route(
            routes!(deposit),
            Access::signed_in(),
            &[ApiError::VALIDATION_FAILED],
        )
        .route(routes!(read_owner), Access::signed_in(), &[])
        .route(
            routes!(whoami),
            Access::public(),
            &[UNAUTHENTICATED, TOKEN_EXPIRED],
        )
}

/// The app of [`routes`], whose verifier accepts [`TOKEN`] and counts its calls, on a clock
/// the test moves.
struct Fixture {
    app: HttpApp,
    client: TestClient,
    clock: Arc<FixedClock>,
    calls: Arc<AtomicUsize>,
    user_id: UserId,
}

impl Fixture {
    fn new() -> Self {
        let user_id = UserId::generate();
        let principal = Principal {
            user_id,
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: start() + LIFETIME,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let verifier = Counting {
            tokens: FixedTokens::new().with(TOKEN, principal),
            calls: Arc::clone(&calls),
        };
        let clock = Arc::new(FixedClock::new(start()));
        let app = HttpApp::builder(fixture_metrics())
            .routes(routes())
            .authentication(Arc::new(verifier), clock.clone())
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self {
            app,
            client,
            clock,
            calls,
            user_id,
        }
    }

    /// Sends `request` with one `Authorization` header per value of `authorization`.
    async fn send(&self, request: TestRequest, authorization: &[&str]) -> TestResponse {
        let request = authorization.iter().fold(request, |request, value| {
            request.header("authorization", value)
        });
        self.client.send(request).await
    }

    async fn read_owner(&self, authorization: &[&str]) -> TestResponse {
        let request = TestRequest::new("GET", "/api/v1/owner");
        self.send(request, authorization).await
    }

    async fn whoami(&self, authorization: &[&str]) -> TestResponse {
        let request = TestRequest::new("GET", "/api/v1/whoami");
        self.send(request, authorization).await
    }

    async fn deposit(&self, body: &Value, authorization: &[&str]) -> TestResponse {
        let request = TestRequest::new("POST", "/api/v1/vault").json(body);
        self.send(request, authorization).await
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

/// A 401 envelope with `code`, which tells the client to send a bearer token.
fn assert_refused(response: &TestResponse, code: &str) {
    assert_error(response, 401, code);
    assert_eq!(response.header("www-authenticate"), Some("Bearer"));
}

fn assert_owner(response: &TestResponse, user_id: UserId) {
    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"]["userId"], user_id.to_string());
}

#[tokio::test]
async fn a_signed_in_route_refuses_every_request_without_an_accepted_bearer_token() {
    let fixture = Fixture::new();
    let bearer = bearer();
    let basic = format!("Basic {TOKEN}");
    let no_header: &[&str] = &[];
    let refused: [(&str, &[&str]); 11] = [
        ("no header", no_header),
        ("another scheme", &["Basic dXNlcjpwYXNzd29yZA=="]),
        ("an accepted token under another scheme", &[&basic]),
        ("the token alone", &[TOKEN]),
        ("the scheme alone", &["Bearer"]),
        ("an empty token", &["Bearer "]),
        ("a blank token", &["Bearer    "]),
        (
            "a token the verifier does not know",
            &["Bearer someone-else"],
        ),
        ("a value that is not visible ASCII", &["Bearer tökén"]),
        (
            "the scheme glued to the token",
            &["Bearertoken-of-the-fixture"],
        ),
        ("two headers", &[&bearer, &bearer]),
    ];

    for (case, authorization) in refused {
        let response = fixture
            .deposit(&json!({ "amount": 5 }), authorization)
            .await;

        assert_eq!(response.status, 401, "{case}");
        assert_refused(&response, UNAUTHENTICATED);
    }
}

#[tokio::test]
async fn a_signed_in_route_runs_its_handler_for_an_accepted_token_in_any_case_of_the_scheme() {
    let fixture = Fixture::new();
    let lower = format!("bearer {TOKEN}");
    let spaced = format!("Bearer   {TOKEN}");

    for authorization in [bearer(), lower, spaced] {
        let response = fixture
            .deposit(&json!({ "amount": 5 }), &[&authorization])
            .await;

        assert_eq!(response.status, 200, "{authorization}");
        assert_eq!(response.json()["data"], json!({ "amount": 5 }));
    }
}

#[tokio::test]
async fn the_guard_answers_before_the_handler_reads_the_body() {
    let fixture = Fixture::new();
    let request = TestRequest::new("POST", "/api/v1/vault")
        .header("content-type", "application/json")
        .body("not json");

    let response = fixture.send(request, &[]).await;

    assert_refused(&response, UNAUTHENTICATED);
}

#[tokio::test]
async fn a_wrong_method_on_a_signed_in_route_is_still_not_allowed_without_a_token() {
    let fixture = Fixture::new();

    let response = fixture
        .send(TestRequest::new("DELETE", "/api/v1/vault"), &[])
        .await;

    assert_error(&response, 405, "METHOD_NOT_ALLOWED");
}

#[tokio::test]
async fn the_guard_reads_the_time_from_the_clock_it_was_given() {
    let fixture = Fixture::new();
    let bearer = bearer();

    let before = fixture.read_owner(&[&bearer]).await;
    fixture.clock.advance(LIFETIME);
    let at_the_expiry = fixture.read_owner(&[&bearer]).await;

    assert_owner(&before, fixture.user_id);
    assert_refused(&at_the_expiry, TOKEN_EXPIRED);
}

#[tokio::test]
async fn signed_in_hands_the_handler_the_principal_the_guard_verified_once() {
    let fixture = Fixture::new();

    let response = fixture.read_owner(&[&bearer()]).await;

    assert_owner(&response, fixture.user_id);
    assert_eq!(fixture.calls(), 1);
}

#[tokio::test]
async fn signed_in_checks_the_token_itself_on_a_public_route() {
    let fixture = Fixture::new();
    let bearer = bearer();

    let without = fixture.whoami(&[]).await;
    let with = fixture.whoami(&[&bearer]).await;
    fixture.clock.advance(LIFETIME);
    let expired = fixture.whoami(&[&bearer]).await;

    assert_refused(&without, UNAUTHENTICATED);
    assert_owner(&with, fixture.user_id);
    assert_refused(&expired, TOKEN_EXPIRED);
}

#[tokio::test]
async fn a_public_route_answers_whatever_token_it_is_sent() {
    let fixture = Fixture::new();

    let response = fixture
        .send(
            TestRequest::new("GET", "/api/v1/health/live"),
            &["Bearer someone-else"],
        )
        .await;

    assert_eq!(response.status, 200);
    assert_eq!(fixture.calls(), 0);
}

fn operation_of<'a>(
    document: &'a OpenApi,
    path: &str,
    method: HttpMethod,
) -> &'a utoipa::openapi::path::Operation {
    document.paths.get_path_operation(path, method).unwrap()
}

/// The keys `route` writes, and the description of the 401, `null` where one is missing.
fn access_of(document: &OpenApi, path: &str, method: HttpMethod) -> Value {
    let operation = operation_of(document, path, method);
    let extensions = operation.extensions.as_ref().unwrap();
    let unauthorized = match operation.responses.responses.get("401") {
        Some(RefOr::T(response)) => json!(response.description),
        _ => Value::Null,
    };
    json!({
        "x-permission": extensions.get("x-permission"),
        "x-plan-feature": extensions.get("x-plan-feature"),
        "x-error-codes": extensions.get("x-error-codes"),
        "401": unauthorized,
    })
}

#[test]
fn a_signed_in_route_lists_the_codes_of_a_refused_token_and_documents_the_401() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();

    assert_eq!(
        access_of(document, "/api/v1/vault", HttpMethod::Post),
        json!({
            "x-permission": "signed_in",
            "x-plan-feature": "none",
            "x-error-codes": [TOKEN_EXPIRED, UNAUTHENTICATED, ApiError::VALIDATION_FAILED],
            "401": "The access token is missing, not valid or expired",
        })
    );
    assert_eq!(metadata_problems(document), Vec::<String>::new());
}

#[test]
fn a_public_route_keeps_its_own_codes_and_its_own_401() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();

    assert_eq!(
        access_of(document, "/api/v1/whoami", HttpMethod::Get),
        json!({
            "x-permission": "public",
            "x-plan-feature": "none",
            "x-error-codes": [TOKEN_EXPIRED, UNAUTHENTICATED],
            "401": "No accepted token",
        })
    );
    let live = operation_of(document, "/api/v1/health/live", HttpMethod::Get);
    assert!(!live.responses.responses.contains_key("401"));
}

#[test]
fn build_refuses_a_signed_in_route_without_authentication() {
    let refused = HttpApp::builder(fixture_metrics())
        .routes(routes())
        .build()
        .err()
        .unwrap();

    assert_eq!(
        refused.problems(),
        ["a route is signed in, but the app has no authentication: \
          call HttpAppBuilder::authentication"]
    );
}

/// The status the routes answer `path` with when served as they are, by no app: so with no
/// authentication at all.
async fn status_without_an_app(path: &str, authorization: &str) -> StatusCode {
    let (router, _) = routes().into_router().unwrap().split_for_parts();
    let request = Request::get(path)
        .header("authorization", authorization)
        .body(Body::empty())
        .unwrap();
    router.oneshot(request).await.unwrap().status()
}

#[tokio::test]
async fn a_route_served_without_authentication_fails_rather_than_letting_the_request_in() {
    let bearer = bearer();

    let guarded = status_without_an_app("/owner", &bearer).await;
    let public = status_without_an_app("/whoami", &bearer).await;

    assert_eq!(guarded, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(public, StatusCode::INTERNAL_SERVER_ERROR);
}
