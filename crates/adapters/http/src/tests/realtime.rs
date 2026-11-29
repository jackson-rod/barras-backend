//! The realtime gateway in the OpenAPI document (spec §8; plan, appendix A.6): the schemas of its
//! frames join `components.schemas`, and `x-realtime`, which describes its route, the root of the
//! document, in the call that serves the route. `build` refuses a schema name the document holds
//! with another shape, and a reference in a given schema to a schema the document lacks.
//! `TestClient` holds the route's error answers to the codes `x-realtime` lists for it and the
//! common ones.

use std::error::Error;
use std::fmt;

use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use barras_kernel::{AppError, ErrorKind};
use serde::Serialize;
use serde_json::json;
use utoipa::openapi::schema::{AllOf, AnyOf, Array, ArrayItems, Object, OneOf, Schema};
use utoipa::openapi::{Ref, RefOr};
use utoipa::{PartialSchema, ToSchema};

use super::support::{assert_error, fixture_metrics, fixture_routes};
use crate::testing::TestClient;
use crate::{
    ApiError, COMMON_ERROR_CODES, CloseCode, ErrorEnvelope, HttpApp, HttpAppBuilder,
    RealtimeChannel, RealtimeDescription, metadata_problems,
};

/// Where the realtime gateway's route is served.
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

/// A door that answers a bare 426, as axum's websocket extractor answers a request that came
/// over no connection, such as one sent in process.
async fn not_upgradable() -> Response {
    StatusCode::UPGRADE_REQUIRED.into_response()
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

/// What the gateway says of itself, its route at `DOOR`.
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

/// The fixture routes and the refusing door, documented with `schemas` and `description`.
fn with_gateway(
    schemas: Vec<(String, RefOr<Schema>)>,
    description: RealtimeDescription,
) -> HttpAppBuilder {
    HttpApp::builder(fixture_metrics())
        .routes(fixture_routes())
        .realtime(get(refuse), schemas, description)
}

/// The problems `build` gives for `builder`.
fn problems_of(builder: HttpAppBuilder) -> Vec<String> {
    let Err(error) = builder.build() else {
        panic!("the app was built");
    };
    error.problems().to_vec()
}

/// A reference to the schema `name` of `components.schemas`.
fn reference(name: &str) -> Ref {
    Ref::from_schema_name(name)
}

#[test]
fn the_frames_join_the_components_and_x_realtime_the_root() {
    let app = with_gateway(frames(), description()).build().unwrap();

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

    let app = with_gateway(frames(), description).build().unwrap();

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

    let built = with_gateway(schemas, description()).build();

    let app = built.unwrap();
    assert_eq!(metadata_problems(app.openapi()), Vec::<String>::new());
}

#[test]
fn a_schema_name_the_document_holds_with_another_shape_is_refused() {
    let mut schemas = frames();
    schemas.extend(schemas_of::<clashing::HealthStatus>());

    let problems = problems_of(with_gateway(schemas, description()));

    assert_eq!(
        problems,
        ["the realtime gateway brings a schema HealthStatus unlike the one of that name"]
    );
}

#[test]
fn two_schemas_of_one_name_with_two_shapes_are_refused() {
    let mut schemas = frames();
    schemas.extend(schemas_of::<clashing::Tick>());

    let problems = problems_of(with_gateway(schemas, description()));

    assert_eq!(
        problems,
        ["the realtime gateway brings a schema TickEvent unlike the one of that name"]
    );
}

// `T::schema()` without `T::schemas()` leaves a reference to nothing in the document.
#[test]
fn a_schema_given_without_the_schemas_it_refers_to_is_refused() {
    let mut schemas = vec![(TickEvent::name().into_owned(), TickEvent::schema())];
    schemas.extend(schemas_of::<AuthFrame>());

    let problems = problems_of(with_gateway(schemas, description()));

    assert_eq!(
        problems,
        [
            "the realtime schema TickEvent refers to #/components/schemas/TickData, which \
             components.schemas lacks"
        ]
    );
}

#[test]
fn a_reference_to_a_schema_the_document_lacks_is_refused_wherever_the_schema_holds_it() {
    let object = Object::builder()
        .property("inProperty", reference("InProperty"))
        .additional_properties(Some(reference("InValues")))
        .property_names(Some(OneOf::builder().item(reference("InNames")).build()))
        .content_schema(Some(reference("InObjectContent")));
    let array = Array::builder()
        .items(reference("InItems"))
        .content_schema(Some(reference("InArrayContent")));
    // Items fixed by their place, and no others: `items` is `false`.
    let tuple = Array::builder()
        .items(ArrayItems::False)
        .prefix_items([AllOf::builder().item(reference("InPrefix")).build()]);
    let everywhere = AnyOf::builder()
        .item(object)
        .item(array)
        .item(tuple)
        .item(Ref::new("#/components/responses/Elsewhere"));
    let mut schemas = frames();
    schemas.push(("Everywhere".to_owned(), everywhere.into()));

    let problems = problems_of(with_gateway(schemas, description()));

    let lacked = [
        "#/components/responses/Elsewhere",
        "#/components/schemas/InArrayContent",
        "#/components/schemas/InItems",
        "#/components/schemas/InNames",
        "#/components/schemas/InObjectContent",
        "#/components/schemas/InPrefix",
        "#/components/schemas/InProperty",
        "#/components/schemas/InValues",
    ];
    let expected: Vec<String> = lacked
        .iter()
        .map(|reference| {
            format!(
                "the realtime schema Everywhere refers to {reference}, which components.schemas \
                 lacks"
            )
        })
        .collect();
    assert_eq!(problems, expected);
}

#[tokio::test]
async fn the_route_is_served_at_the_path_its_description_gives() {
    let mut description = description();
    description.path = "/api/v1/elsewhere".to_owned();
    let app = with_gateway(frames(), description).build().unwrap();
    let client = TestClient::new(&app);

    let elsewhere = client.get("/api/v1/elsewhere").await;
    let door = client.get(DOOR).await;

    assert_error(&elsewhere, 429, FIXTURE_LIMITED);
    assert_error(&door, 404, ApiError::ROUTE_NOT_FOUND);
    let document = serde_json::to_value(app.openapi()).unwrap();
    assert_eq!(document["x-realtime"]["path"], "/api/v1/elsewhere");
}

#[tokio::test]
async fn a_code_x_realtime_lists_for_the_realtime_route_passes() {
    let app = with_gateway(frames(), description()).build().unwrap();

    let response = TestClient::new(&app).get(DOOR).await;

    assert_error(&response, 429, FIXTURE_LIMITED);
}

#[tokio::test]
#[should_panic(
    expected = "GET /api/v1/realtime answered 429 FIXTURE_LIMITED, a code that neither the \
                errorCodes of x-realtime nor x-common-error-codes lists"
)]
async fn a_code_x_realtime_does_not_list_for_the_realtime_route_fails_the_test() {
    let mut description = description();
    description.error_codes.clear();
    let app = with_gateway(frames(), description).build().unwrap();

    TestClient::new(&app).get(DOOR).await;
}

#[tokio::test]
async fn a_bare_429_of_the_realtime_route_is_rate_limited_and_keeps_its_retry_after() {
    let mut description = description();
    description.error_codes = vec![ApiError::RATE_LIMITED.to_owned()];
    let app = HttpApp::builder(fixture_metrics())
        .realtime(get(limit), frames(), description)
        .build()
        .unwrap();

    let response = TestClient::new(&app).get(DOOR).await;

    assert_error(&response, 429, ApiError::RATE_LIMITED);
    assert_eq!(response.header("retry-after"), Some("30"));
}

// The safety net makes the bare 426 `MALFORMED_REQUEST` at 426. `x-realtime` documents no
// status, so a common code passes only at the status the adapter gives it.
#[tokio::test]
#[should_panic(
    expected = "GET /api/v1/realtime answered 426 MALFORMED_REQUEST, a common code at another \
                status than its own"
)]
async fn a_common_code_of_the_realtime_route_at_another_status_than_its_own_fails_the_test() {
    let app = HttpApp::builder(fixture_metrics())
        .realtime(get(not_upgradable), frames(), description())
        .build()
        .unwrap();

    TestClient::new(&app).get(DOOR).await;
}
