//! `PathIds` (BAR-22 spec §3.15; BAR-23 plan R2, S6): a path's ids are read in the one spelling
//! every id prints, and any other segment answers the common 404 that a path naming nothing
//! answers; a count other than the handler's, a mistake of the app, answers 500.

use axum::extract::FromRequestParts;
use axum::http::Request;
use axum::response::IntoResponse;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::routes;

use super::support::{assert_error, fixture_metrics};
use crate::testing::TestClient;
use crate::{Access, ApiResult, ApiRouter, ApiSuccess, HttpApp, PathIds, SuccessEnvelope};

const FIRST: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b";
const SECOND: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c";

/// The ids a route read, as they print.
#[derive(Serialize, ToSchema)]
struct Read {
    ids: Vec<String>,
}

fn read<const N: usize>(PathIds(ids): PathIds<N>) -> ApiResult<Read> {
    let ids = ids.iter().map(ToString::to_string).collect();
    Ok(ApiSuccess::ok("Read", Read { ids }))
}

/// Reads the two ids of its path.
#[utoipa::path(
    get,
    path = "/pairs/{first}/{second}",
    tag = "fixtures",
    params(
        ("first" = String, Path, format = "uuid", description = "The first id"),
        ("second" = String, Path, format = "uuid", description = "The second id"),
    ),
    responses((status = 200, description = "The ids read", body = SuccessEnvelope<Read>)),
)]
async fn pair(ids: PathIds<2>) -> ApiResult<Read> {
    read(ids)
}

/// Asks for two ids on a path that holds one: a handler written for another path.
#[utoipa::path(
    get,
    path = "/singles/{id}",
    tag = "fixtures",
    params(("id" = String, Path, format = "uuid", description = "The id")),
    responses((status = 200, description = "Never: the count is wrong", body = SuccessEnvelope<Read>)),
)]
async fn miscounted(ids: PathIds<2>) -> ApiResult<Read> {
    read(ids)
}

fn client() -> TestClient {
    let routes = ApiRouter::new()
        .route(routes!(pair), Access::public(), &[])
        .route(routes!(miscounted), Access::public(), &[]);
    let app = HttpApp::builder(fixture_metrics())
        .routes(routes)
        .build()
        .unwrap();
    TestClient::new(&app)
}

#[tokio::test]
async fn the_ids_of_a_path_are_read_in_their_order() {
    let response = client()
        .get(&format!("/api/v1/pairs/{FIRST}/{SECOND}"))
        .await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"]["ids"],
        serde_json::json!([FIRST, SECOND])
    );
}

#[tokio::test]
async fn a_segment_in_another_spelling_or_no_id_names_no_route() {
    let upper = FIRST.to_uppercase();
    let simple = FIRST.replace('-', "");
    for segment in [upper.as_str(), simple.as_str(), "not-an-id", "%FF"] {
        let response = client()
            .get(&format!("/api/v1/pairs/{FIRST}/{segment}"))
            .await;

        assert_error(&response, 404, "ROUTE_NOT_FOUND");
        let text = String::from_utf8_lossy(response.bytes()).into_owned();
        assert!(!text.contains(segment), "{segment}: {text}");
    }
}

#[tokio::test]
async fn a_route_template_with_another_count_of_ids_is_a_mistake_of_the_app() {
    let response = client().get(&format!("/api/v1/singles/{FIRST}")).await;

    assert_error(&response, 500, "INTERNAL_ERROR");
}

#[tokio::test]
async fn a_request_no_route_matched_is_a_mistake_of_the_app() {
    let (mut parts, ()) = Request::new(()).into_parts();

    let rejection = PathIds::<1>::from_request_parts(&mut parts, &())
        .await
        .unwrap_err();

    assert_eq!(rejection.into_response().status(), 500);
}
