//! The favourites' routes of `barras-api` (BAR-36 plan, task 3), in-process through `TestClient`,
//! on the app `build_app` wires, for people who signed up: a star belongs to a person, whose row it
//! names. The tests on the offline app need no container.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

#[allow(dead_code)] // shared with the tests of capital and of Home, which use the rest of it
mod support;

use std::sync::Arc;

use barras_adapter_http::testing::{TestClient, TestRequest};
use barras_api::{Dependencies, build_app};
use barras_kernel::{Entitlements, FixedTokens, InstrumentId, Principal, Role, SessionId, UserId};
use serde_json::{Value, json};
use support::{ANA, App, BEA, assert_error, signed_in};
use time::{Duration, OffsetDateTime};

/// Bitcoin's id, as the migration that lists Bitstamp's cryptos gives it.
const BITCOIN: &str = "01a295e5-e000-7000-8000-0000000a0001";

const TOKEN: &str = "token-of-the-test";
const EXPIRED_TOKEN: &str = "token-that-expired";

/// Each route, as its method and its path.
fn routes() -> [(&'static str, String); 3] {
    let one = format!("/me/favorites/{BITCOIN}");
    [
        ("GET", "/me/favorites".to_owned()),
        ("PUT", one.clone()),
        ("DELETE", one),
    ]
}

async fn change(app: &App, method: &str, token: &str, id: &str) {
    let path = format!("/me/favorites/{id}");
    let response = app.send(method, &path, token, None).await;
    assert_eq!(response.status, 200, "{}", response.json());
    assert_eq!(response.json()["data"], Value::Null);
}

async fn starred(app: &App, token: &str) -> Vec<String> {
    let favorites = app.get(token, "/me/favorites").await;
    let items = favorites["items"].as_array().unwrap().iter();
    items
        .map(|item| item["instrument"]["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_person_stars_and_removes_an_instrument_and_no_one_else_sees_it() {
    let app = App::start().await;
    let (ana, bea) = (app.sign_in(ANA).await, app.sign_in(BEA).await);
    let page = format!("/markets/{BITCOIN}");
    assert_eq!(app.get(&ana, "/me/favorites").await, json!({ "items": [] }));

    for _ in 0..2 {
        change(&app, "PUT", &ana, BITCOIN).await;
        assert_eq!(starred(&app, &ana).await, [BITCOIN]);
    }
    assert_eq!(app.get(&ana, &page).await["favorite"], true);
    assert_eq!(starred(&app, &bea).await, Vec::<String>::new());
    assert_eq!(app.get(&bea, &page).await["favorite"], false);

    // Bea's removal reaches none of Ana's.
    change(&app, "DELETE", &bea, BITCOIN).await;
    assert_eq!(starred(&app, &ana).await, [BITCOIN]);

    for _ in 0..2 {
        change(&app, "DELETE", &ana, BITCOIN).await;
        assert_eq!(starred(&app, &ana).await, Vec::<String>::new());
    }
    assert_eq!(app.get(&ana, &page).await["favorite"], false);
}

#[tokio::test]
async fn the_51st_star_and_one_on_an_unknown_instrument_are_refused() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let markets = app.get(&ana, "/markets").await;
    let next = markets["next"].as_str().unwrap();
    let rest = app.get(&ana, &format!("/markets?after={next}")).await;
    let id_of = |item: &Value| item["instrument"]["id"].as_str().unwrap().to_owned();
    let first: Vec<_> = markets["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(id_of)
        .collect();

    let unknown = format!("/me/favorites/{}", InstrumentId::generate());
    let not_found = app.send("PUT", &unknown, &ana, None).await;
    assert_error(&not_found, 404, "INSTRUMENT_NOT_FOUND");
    change(&app, "DELETE", &ana, &InstrumentId::generate().to_string()).await;

    for id in &first {
        change(&app, "PUT", &ana, id).await;
    }
    let past = format!("/me/favorites/{}", id_of(&rest["items"][0]));
    let refused = app.send("PUT", &past, &ana, None).await;

    assert_error(&refused, 409, "FAVORITE_LIMIT_REACHED");
    assert_eq!(starred(&app, &ana).await.len(), 50);
}

/// The offline app, whose verifier knows a person's token and one that expired.
fn offline() -> TestClient {
    let now = OffsetDateTime::now_utc();
    let principal = Principal {
        user_id: UserId::generate(),
        session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000001").unwrap(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at: now + Duration::minutes(15),
        signed_in_at: Some(now),
    };
    let expired = Principal {
        expires_at: now - Duration::SECOND,
        ..principal
    };
    let tokens = FixedTokens::new()
        .with(TOKEN, principal)
        .with(EXPIRED_TOKEN, expired);
    let dependencies = Dependencies {
        verifier: Arc::new(tokens),
        ..Dependencies::offline().unwrap()
    };
    TestClient::new(build_app(dependencies).unwrap().http())
}

#[tokio::test]
async fn each_route_answers_unavailable_offline_and_refuses_a_token_missing_or_expired() {
    let client = offline();

    for (method, path) in routes() {
        let down = signed_in(&client, method, &path, TOKEN, None).await;
        assert_error(&down, 503, "MARKETS_UNAVAILABLE");
        let expired = signed_in(&client, method, &path, EXPIRED_TOKEN, None).await;
        assert_error(&expired, 401, "TOKEN_EXPIRED");
        let request = TestRequest::new(method, &format!("/api/v1{path}"));
        assert_error(&client.send(request).await, 401, "UNAUTHENTICATED");
    }
    for method in ["PUT", "DELETE"] {
        let no_id = signed_in(&client, method, "/me/favorites/BTC-USD", TOKEN, None).await;
        assert_error(&no_id, 404, "ROUTE_NOT_FOUND");
    }
}
