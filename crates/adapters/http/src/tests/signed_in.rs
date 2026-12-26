//! The signed-in routes: a route whose `Access` is not public answers 401 with
//! `WWW-Authenticate: Bearer` to a request that carries no accepted bearer token, then 403 when
//! the token's plan lacks the route's feature at the same instant, before its handler or any of
//! its extractors runs. Its operation lists the codes of the guard and documents its 401 and
//! 403. `SignedIn` hands a handler the principal of the request's token, on any route.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, StatusCode};
use barras_kernel::{
    AccessTokenVerifier, AuthError, Clock, Entitlements, Feature, FixedClock, FixedTokens,
    Permission, Plan, Principal, Role, SessionId, UserId,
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

/// The token of a Lite user, whose plan has no feature.
const TOKEN: &str = "token-of-the-fixture";

/// The token of a Pro user, whose plan ends [`PLAN`] after [`start`].
const PRO_TOKEN: &str = "pro-token-of-the-fixture";

/// The codes of a refused token.
const UNAUTHENTICATED: &str = "UNAUTHENTICATED";
const TOKEN_EXPIRED: &str = "TOKEN_EXPIRED";

/// The code of a role that does not grant the route's permission.
const PERMISSION_DENIED: &str = "PERMISSION_DENIED";

/// The code of a plan that does not include the route's feature.
const PLAN_REQUIRED: &str = "PLAN_REQUIRED";

/// The 403 the guard documents.
const REFUSED_ACCESS: &str = "The user's role or plan does not allow this";

/// The 429 the guard documents.
const TOO_MANY: &str = "The user sent too many requests; `Retry-After` says when to try again";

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

/// Forecast what a deposit would earn: a route of a plan feature. Its handler counts its runs,
/// so that a test sees whether the guard let the request in.
#[utoipa::path(
    post,
    path = "/forecast",
    tag = "fixtures",
    request_body = Deposit,
    responses(
        (status = 200, description = "Forecast", body = SuccessEnvelope<Receipt>),
        (status = 422, description = "Not a deposit", body = ErrorEnvelope),
    ),
)]
async fn forecast(
    State(runs): State<Arc<AtomicUsize>>,
    ValidatedJson(deposit): ValidatedJson<Deposit>,
) -> ApiResult<Receipt> {
    runs.fetch_add(1, Ordering::SeqCst);
    let receipt = Receipt {
        amount: deposit.amount,
    };
    Ok(ApiSuccess::ok("Forecast", receipt))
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

/// Read who the token belongs to, on a public route, where `SignedIn` has no principal to hand
/// over. Its 401 and its codes are its own, which the router keeps.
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

/// How long after [`start`] [`TOKEN`] and [`PRO_TOKEN`] expire.
const LIFETIME: Duration = Duration::minutes(15);

/// How long after [`start`] the plan of [`PRO_TOKEN`] ends: before its token expires.
const PLAN: Duration = Duration::minutes(5);

/// The fixture routes; the handler of `/forecast` counts its runs in `runs`.
fn routes(runs: Arc<AtomicUsize>) -> ApiRouter {
    let forecast = ApiRouter::<Arc<AtomicUsize>>::new()
        .route(
            routes!(forecast),
            Access::to_with_feature(Permission::AccountRead, Feature::Assistant),
            &[ApiError::VALIDATION_FAILED],
        )
        .with_state(runs);
    ApiRouter::new()
        .route(
            routes!(deposit),
            Access::to(Permission::AccountWrite),
            &[ApiError::VALIDATION_FAILED],
        )
        .route(
            routes!(read_owner),
            Access::to(Permission::AccountRead),
            &[],
        )
        .route(
            routes!(whoami),
            Access::public(),
            &[UNAUTHENTICATED, TOKEN_EXPIRED],
        )
        .merge(forecast)
}

/// A Trader of `user_id` on `entitlements`, whose token expires [`LIFETIME`] after [`start`].
fn trader(user_id: UserId, entitlements: Entitlements) -> Principal {
    Principal {
        user_id,
        session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000001").unwrap(),
        role: Role::Trader,
        entitlements,
        expires_at: start() + LIFETIME,
        signed_in_at: None,
    }
}

/// The app of [`routes`], whose verifier accepts [`TOKEN`] and [`PRO_TOKEN`] and counts its
/// calls, on a clock the test moves.
struct Fixture {
    app: HttpApp,
    client: TestClient,
    clock: Arc<FixedClock>,
    calls: Arc<AtomicUsize>,
    runs: Arc<AtomicUsize>,
    user_id: UserId,
}

impl Fixture {
    fn new() -> Self {
        let user_id = UserId::generate();
        let pro = Entitlements::new(Plan::Pro, Some(start() + PLAN));
        let tokens = FixedTokens::new()
            .with(TOKEN, trader(user_id, Entitlements::lite()))
            .with(PRO_TOKEN, trader(user_id, pro));
        let calls = Arc::new(AtomicUsize::new(0));
        let verifier = Counting {
            tokens,
            calls: Arc::clone(&calls),
        };
        let clock = Arc::new(FixedClock::new(start()));
        let runs = Arc::new(AtomicUsize::new(0));
        let app = HttpApp::builder(fixture_metrics())
            .routes(routes(Arc::clone(&runs)))
            .authentication(Arc::new(verifier), clock.clone())
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self {
            app,
            client,
            clock,
            calls,
            runs,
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

    /// How many times the handler of `/forecast` ran.
    fn runs(&self) -> usize {
        self.runs.load(Ordering::SeqCst)
    }
}

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

fn pro_bearer() -> String {
    format!("Bearer {PRO_TOKEN}")
}

/// A body `/forecast` takes.
const A_DEPOSIT: &str = r#"{"amount":5}"#;

/// A request to `/forecast` with `body`, sent as JSON.
fn forecast_of(body: &'static str) -> TestRequest {
    TestRequest::new("POST", "/api/v1/forecast")
        .header("content-type", "application/json")
        .body(body)
}

/// A 401 envelope with `code`, which tells the client to send a bearer token.
fn assert_refused(response: &TestResponse, code: &str) {
    assert_error(response, 401, code);
    assert_eq!(response.header("www-authenticate"), Some("Bearer"));
}

/// A 403 envelope with `code`. A new token would not change the answer, so it carries no
/// `WWW-Authenticate`.
fn assert_forbidden(response: &TestResponse, code: &str) {
    assert_error(response, 403, code);
    assert_eq!(response.header("www-authenticate"), None);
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
async fn signed_in_on_a_public_route_fails_without_reading_the_token() {
    let fixture = Fixture::new();
    let bearer = bearer();

    let with = fixture.whoami(&[&bearer]).await;
    let without = fixture.whoami(&[]).await;

    assert_error(&with, 500, ApiError::INTERNAL_ERROR);
    assert_error(&without, 500, ApiError::INTERNAL_ERROR);
    assert_eq!(fixture.calls(), 0);
}

#[tokio::test]
async fn a_plan_without_the_feature_is_refused_before_the_body_is_read_or_the_handler_runs() {
    let fixture = Fixture::new();
    let bearer = bearer();

    let unreadable = fixture.send(forecast_of("not json"), &[&bearer]).await;
    let readable = fixture.send(forecast_of(A_DEPOSIT), &[&bearer]).await;

    assert_forbidden(&unreadable, PLAN_REQUIRED);
    assert_forbidden(&readable, PLAN_REQUIRED);
    assert_eq!(fixture.runs(), 0);
}

#[tokio::test]
async fn a_plan_with_the_feature_runs_the_handler_until_the_plan_ends_by_the_clock() {
    let fixture = Fixture::new();
    let pro = pro_bearer();

    let before = fixture.send(forecast_of(A_DEPOSIT), &[&pro]).await;
    fixture.clock.advance(PLAN);
    let at_its_end = fixture.send(forecast_of(A_DEPOSIT), &[&pro]).await;

    assert_eq!(before.status, 200);
    assert_eq!(before.json()["data"], json!({ "amount": 5 }));
    assert_forbidden(&at_its_end, PLAN_REQUIRED);
    assert_eq!(fixture.runs(), 1);
}

#[tokio::test]
async fn past_the_writes_of_a_minute_the_guard_answers_429_and_still_reads() {
    let fixture = Fixture::new();
    // Each is refused by its route, and counts as any other.
    for _ in 0..120 {
        let refused = fixture.deposit(&json!({ "amount": 0 }), &[&bearer()]).await;
        assert_error(&refused, 422, ApiError::VALIDATION_FAILED);
    }

    let unread = fixture.deposit(&json!({ "amount": 0 }), &[&bearer()]).await;

    assert_error(&unread, 429, ApiError::RATE_LIMITED);
    let wait: u64 = unread.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=60).contains(&wait), "{wait}");
    // The token and the plan are weighed first, and a read has a count of its own.
    let stranger = fixture.deposit(&json!({ "amount": 1 }), &[]).await;
    assert_refused(&stranger, UNAUTHENTICATED);
    assert_owner(&fixture.read_owner(&[&bearer()]).await, fixture.user_id);
}

#[tokio::test]
async fn a_refused_token_is_answered_401_before_the_plan_is_weighed() {
    let fixture = Fixture::new();
    let bearer = bearer();

    let without = fixture.send(forecast_of(A_DEPOSIT), &[]).await;
    fixture.clock.advance(LIFETIME);
    let expired = fixture.send(forecast_of(A_DEPOSIT), &[&bearer]).await;

    assert_refused(&without, UNAUTHENTICATED);
    assert_refused(&expired, TOKEN_EXPIRED);
    assert_eq!(fixture.runs(), 0);
}

/// How far [`Stepping`] moves each time it is read.
const STEP: Duration = Duration::minutes(1);

/// A clock that moves on by [`STEP`] each time it is read.
struct Stepping {
    now: Mutex<OffsetDateTime>,
}

impl Clock for Stepping {
    fn now(&self) -> OffsetDateTime {
        let mut now = self.now.lock().unwrap();
        let read = *now;
        *now += STEP;
        read
    }
}

#[tokio::test]
async fn the_guard_judges_the_token_and_the_plan_at_one_reading_of_the_clock() {
    // The token and the plan both end one step after the start, so a second reading of the
    // clock would fall on the end of one of them and refuse the request.
    let principal = Principal {
        entitlements: Entitlements::new(Plan::Pro, Some(start() + STEP)),
        expires_at: start() + STEP,
        signed_in_at: None,
        ..trader(UserId::generate(), Entitlements::lite())
    };
    let clock = Stepping {
        now: Mutex::new(start()),
    };
    let app = HttpApp::builder(fixture_metrics())
        .routes(routes(Arc::default()))
        .authentication(
            Arc::new(FixedTokens::new().with(PRO_TOKEN, principal)),
            Arc::new(clock),
        )
        .build()
        .unwrap();
    let request = forecast_of(A_DEPOSIT).header("authorization", &pro_bearer());

    let response = TestClient::new(&app).send(request).await;

    assert_eq!(response.status, 200);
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

/// The keys `route` writes, and the descriptions of the 401, the 403 and the 429, `null`
/// where one is missing.
fn access_of(document: &OpenApi, path: &str, method: HttpMethod) -> Value {
    let operation = operation_of(document, path, method);
    let extensions = operation.extensions.as_ref().unwrap();
    let description = |status| match operation.responses.responses.get(status) {
        Some(RefOr::T(response)) => json!(response.description),
        _ => Value::Null,
    };
    json!({
        "x-permission": extensions.get("x-permission"),
        "x-plan-feature": extensions.get("x-plan-feature"),
        "x-error-codes": extensions.get("x-error-codes"),
        "401": description("401"),
        "403": description("403"),
        "429": description("429"),
    })
}

#[test]
fn a_signed_in_route_lists_the_codes_of_the_guard_and_documents_its_401_403_and_429() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();

    assert_eq!(
        access_of(document, "/api/v1/vault", HttpMethod::Post),
        json!({
            "x-permission": "account:write",
            "x-plan-feature": "none",
            "x-error-codes": [PERMISSION_DENIED, ApiError::RATE_LIMITED, TOKEN_EXPIRED, UNAUTHENTICATED, ApiError::VALIDATION_FAILED],
            "401": "The access token is missing, not valid or expired",
            "403": REFUSED_ACCESS,
            "429": TOO_MANY,
        })
    );
    assert_eq!(metadata_problems(document), Vec::<String>::new());
}

#[test]
fn a_route_of_a_plan_feature_names_it_and_lists_plan_required() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();

    assert_eq!(
        access_of(document, "/api/v1/forecast", HttpMethod::Post),
        json!({
            "x-permission": "account:read",
            "x-plan-feature": "ASSISTANT",
            "x-error-codes": [PERMISSION_DENIED, PLAN_REQUIRED, ApiError::RATE_LIMITED, TOKEN_EXPIRED, UNAUTHENTICATED, ApiError::VALIDATION_FAILED],
            "401": "The access token is missing, not valid or expired",
            "403": REFUSED_ACCESS,
            "429": TOO_MANY,
        })
    );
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
            "403": null,
            "429": null,
        })
    );
    let live = operation_of(document, "/api/v1/health/live", HttpMethod::Get);
    assert!(!live.responses.responses.contains_key("401"));
    assert!(!live.responses.responses.contains_key("403"));
}

#[test]
fn build_refuses_a_signed_in_route_without_authentication() {
    let refused = HttpApp::builder(fixture_metrics())
        .routes(routes(Arc::default()))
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
    let (router, _) = routes(Arc::default())
        .into_router()
        .unwrap()
        .split_for_parts();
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
