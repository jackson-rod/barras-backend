//! The realtime events in the OpenAPI document (spec §8; plan, appendix A.6): the schemas of the
//! gateway's frames join `components.schemas`, and `x-realtime`, which describes the upgrade
//! route, the root of the document. `build` refuses a schema name the document holds with
//! another shape, events given twice, and an `x-realtime` whose path the upgrade route does not
//! serve. `TestClient` holds the upgrade route's error answers to the codes `x-realtime` lists
//! for it and the common ones.

use std::error::Error;
use std::fmt;

use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use barras_kernel::{AppError, ErrorKind};
use serde::Serialize;
use serde_json::json;
use utoipa::ToSchema;
use utoipa::openapi::RefOr;
use utoipa::openapi::schema::Schema;

use super::support::{assert_error, fixture_metrics, fixture_routes};
use crate::testing::TestClient;
use crate::{
    ApiError, COMMON_ERROR_CODES, CloseCode, ErrorEnvelope, HttpApp, HttpAppBuilder,
    RealtimeChannel, RealtimeDescription, metadata_problems,
};

/// Where the realtime gateway's upgrade route is served.
const DOOR: &str = "/api/v1/realtime";

/// The code of [`Limited`].
const FIXTURE_LIMITED: &str = "FIXTURE_LIMITED";

/// What a tick carries.
#[derive(Serialize, ToSchema)]
struct TickData {
    symbol: String,
    price: String,
}

/// A price, at most one a second.
#[derive(Serialize, ToSchema)]
struct TickEvent {
    id: String,
    data: TickData,
}

/// What a client sends first.
#[derive(Serialize, ToSchema)]
struct AuthFrame {
    token: String,
}

/// Types named as others are, with other shapes.
mod clashing {
    use super::*;

    /// Not the health route's answer.
    #[derive(Serialize, ToSchema)]
    pub(super) struct HealthStatus {
        mood: String,
    }

    /// Not the tick the gateway sends.
    #[derive(Serialize, ToSchema)]
    #[schema(as = TickEvent)]
    pub(super) struct Tick {
        price: String,
    }
}

/// A failure of a module the adapter knows nothing about: the limiter refused the connection.
#[derive(Debug)]
struct Limited;

impl fmt::Display for Limited {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("too many connections")
    }
}

impl Error for Limited {}

impl AppError for Limited {
    fn code(&self) -> &'static str {
        FIXTURE_LIMITED
    }

    fn kind(&self) -> ErrorKind {
        ErrorKind::RateLimited
    }
}

/// The door of these tests: it refuses every request, as the gateway's limiter does.
async fn refuse() -> Response {
    ApiError::from(Limited).into_response()
}

/// A door whose limiter refuses every request as a library layer does: a bare 429, with the
/// seconds to wait.
async fn limit() -> Response {
    let wait = [(RETRY_AFTER, HeaderValue::from_static("30"))];
    (StatusCode::TOO_MANY_REQUESTS, wait, "slow down").into_response()
}

/// The schemas of `T`: those it refers to, then its own.
fn schemas_of<T: ToSchema>() -> Vec<(String, RefOr<Schema>)> {
    let mut schemas = Vec::new();
    T::schemas(&mut schemas);
    schemas.push((T::name().into_owned(), T::schema()));
    schemas
}

/// The schemas of the gateway's frames: a tick, with its data, and the auth frame.
fn frames() -> Vec<(String, RefOr<Schema>)> {
    let mut schemas = schemas_of::<TickEvent>();
    schemas.extend(schemas_of::<AuthFrame>());
    schemas
}

/// What the gateway says of itself, its upgrade route at `DOOR`.
fn description() -> RealtimeDescription {
    RealtimeDescription {
        path: DOOR.to_owned(),
        channels: vec![RealtimeChannel {
            name: "market:{symbol}".to_owned(),
            events: vec!["TickEvent".to_owned()],
        }],
        client_frames: vec!["AuthFrame".to_owned()],
        close_codes: vec![
            CloseCode {
                code: 1001,
                meaning: "the server is shutting down".to_owned(),
            },
            CloseCode {
                code: 4401,
                meaning: "the token was refused or has expired".to_owned(),
            },
        ],
        error_codes: vec![FIXTURE_LIMITED.to_owned()],
    }
}

/// The fixture routes and the refusing door.
fn builder() -> HttpAppBuilder {
    HttpApp::builder(fixture_metrics())
        .routes(fixture_routes())
        .upgrade_route(DOOR, get(refuse))
}

/// The problems `build` gives for `builder`.
fn problems_of(builder: HttpAppBuilder) -> Vec<String> {
    let Err(error) = builder.build() else {
        panic!("the app was built");
    };
    error.problems().to_vec()
}

#[test]
fn the_frames_join_the_components_and_x_realtime_the_root() {
    let app = builder()
        .realtime_events(frames(), description())
        .build()
        .unwrap();

    let document = serde_json::to_value(app.openapi()).unwrap();

    let schemas = &document["components"]["schemas"];
    assert_eq!(
        schemas["TickEvent"]["properties"]["data"]["$ref"],
        "#/components/schemas/TickData"
    );
    assert_eq!(schemas["TickData"]["required"], json!(["symbol", "price"]));
    assert_eq!(schemas["AuthFrame"]["required"], json!(["token"]));
    assert_eq!(
        document["x-realtime"],
        json!({
            "path": "/api/v1/realtime",
            "channels": [{ "name": "market:{symbol}", "events": ["TickEvent"] }],
            "clientFrames": ["AuthFrame"],
            "closeCodes": [
                { "code": 1001, "meaning": "the server is shutting down" },
                { "code": 4401, "meaning": "the token was refused or has expired" },
            ],
            "errorCodes": ["FIXTURE_LIMITED"],
        })
    );
    assert_eq!(document["x-common-error-codes"], json!(COMMON_ERROR_CODES));
    assert_eq!(metadata_problems(app.openapi()), Vec::<String>::new());
}

#[test]
fn the_codes_of_the_upgrade_are_written_sorted_and_each_once() {
    let mut description = description();
    description.error_codes = ["FIXTURE_SLOW", FIXTURE_LIMITED, "FIXTURE_SLOW"]
        .map(str::to_owned)
        .to_vec();

    let app = builder()
        .realtime_events(frames(), description)
        .build()
        .unwrap();

    let document = serde_json::to_value(app.openapi()).unwrap();
    assert_eq!(
        document["x-realtime"]["errorCodes"],
        json!(["FIXTURE_LIMITED", "FIXTURE_SLOW"])
    );
}

#[test]
fn a_schema_the_document_holds_with_the_same_shape_is_no_problem() {
    let mut schemas = frames();
    schemas.extend(schemas_of::<ErrorEnvelope>());

    let built = builder().realtime_events(schemas, description()).build();

    let app = built.unwrap();
    assert_eq!(metadata_problems(app.openapi()), Vec::<String>::new());
}

#[test]
fn a_schema_name_the_document_holds_with_another_shape_is_refused() {
    let mut schemas = frames();
    schemas.extend(schemas_of::<clashing::HealthStatus>());

    let problems = problems_of(builder().realtime_events(schemas, description()));

    assert_eq!(
        problems,
        ["the realtime events bring a schema HealthStatus unlike the one of that name"]
    );
}

#[test]
fn two_schemas_of_one_name_with_two_shapes_are_refused() {
    let mut schemas = frames();
    schemas.extend(schemas_of::<clashing::Tick>());

    let problems = problems_of(builder().realtime_events(schemas, description()));

    assert_eq!(
        problems,
        ["the realtime events bring a schema TickEvent unlike the one of that name"]
    );
}

#[test]
fn realtime_events_given_twice_are_refused() {
    let builder = builder()
        .realtime_events(frames(), description())
        .realtime_events(frames(), description());

    assert_eq!(
        problems_of(builder),
        ["the realtime events are given a second time: the app documents them once"]
    );
}

#[test]
fn an_x_realtime_whose_path_no_upgrade_route_serves_is_refused() {
    let without_a_door = HttpApp::builder(fixture_metrics())
        .routes(fixture_routes())
        .realtime_events(frames(), description());
    let door_elsewhere = HttpApp::builder(fixture_metrics())
        .upgrade_route("/api/v1/elsewhere", get(refuse))
        .realtime_events(frames(), description());

    for builder in [without_a_door, door_elsewhere] {
        assert_eq!(
            problems_of(builder),
            [
                "x-realtime describes an upgrade route at /api/v1/realtime, which the app does \
                 not serve"
            ]
        );
    }
}

#[tokio::test]
async fn a_code_x_realtime_lists_for_the_upgrade_route_passes() {
    let app = builder()
        .realtime_events(frames(), description())
        .build()
        .unwrap();

    let response = TestClient::new(&app).get(DOOR).await;

    assert_error(&response, 429, FIXTURE_LIMITED);
}

#[tokio::test]
#[should_panic(
    expected = "GET /api/v1/realtime answered 429 FIXTURE_LIMITED, a code that neither the \
                errorCodes of x-realtime nor x-common-error-codes lists"
)]
async fn a_code_x_realtime_does_not_list_for_the_upgrade_route_fails_the_test() {
    let mut description = description();
    description.error_codes.clear();
    let app = builder()
        .realtime_events(frames(), description)
        .build()
        .unwrap();

    TestClient::new(&app).get(DOOR).await;
}

#[tokio::test]
async fn a_bare_429_of_the_upgrade_route_is_rate_limited_and_keeps_its_retry_after() {
    let mut description = description();
    description.error_codes = vec![ApiError::RATE_LIMITED.to_owned()];
    let app = HttpApp::builder(fixture_metrics())
        .upgrade_route(DOOR, get(limit))
        .realtime_events(frames(), description)
        .build()
        .unwrap();

    let response = TestClient::new(&app).get(DOOR).await;

    assert_error(&response, 429, ApiError::RATE_LIMITED);
    assert_eq!(response.header("retry-after"), Some("30"));
}

#[tokio::test]
#[should_panic(expected = "GET /api/v1/realtime answered 429 FIXTURE_LIMITED")]
async fn without_x_realtime_the_upgrade_route_may_answer_only_the_common_codes() {
    let app = builder().build().unwrap();

    TestClient::new(&app).get(DOOR).await;
}
