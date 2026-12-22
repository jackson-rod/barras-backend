//! The routes of the catalog of instruments (BAR-33 plan R5, R6, R11, S5, S9), over the markets
//! module's use cases on its fake: each answers its shape in camelCase, the pages followed through
//! `next` give every instrument once, a query that breaks a rule names every parameter it breaks at
//! once, each of the module's codes answers its status, and each operation lists its codes and the
//! permission it needs.

use std::sync::Arc;

use barras_kernel::{Entitlements, FixedClock, FixedTokens, Principal, Role, SessionId, UserId};
use barras_markets::application::{GetInstrument, ListInstruments};
use barras_markets::domain::instrument::Instrument;
use barras_markets::domain::instrument_class::InstrumentClass;
use barras_markets::ports::InstrumentStore;
use barras_markets::testing::{FakeInstruments, sample};
use serde_json::{Value, json};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use utoipa::openapi::OpenApi;
use utoipa::openapi::path::HttpMethod;

use super::support::{assert_error, fixture_metrics};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{HttpApp, MarketsUseCases, markets_routes, metadata_problems};

/// The token of the fixture's person.
const TOKEN: &str = "token-of-the-fixture";

/// The session the token names.
const SESSION: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000001";

/// An id that names no instrument.
const UNKNOWN_ID: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b";

/// The time of the fixture's clock.
const NOW: OffsetDateTime = datetime!(2026-12-21 17:00 UTC);

const IS_NOT_VALID: &str = "is not valid";
const IS_NOT_ACCEPTED: &str = "is not one of the accepted values";

/// The app of the markets routes over the fake catalog, which a test steers.
struct Fixture {
    instruments: Arc<FakeInstruments>,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    fn with(instruments: FakeInstruments) -> Self {
        let instruments = Arc::new(instruments);
        let store: Arc<dyn InstrumentStore> = instruments.clone();
        let use_cases = MarketsUseCases {
            list_instruments: ListInstruments {
                instruments: Arc::clone(&store),
            },
            get_instrument: GetInstrument { instruments: store },
        };
        let principal = Principal {
            user_id: UserId::generate(),
            session_id: SessionId::parse(SESSION).unwrap(),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: NOW + Duration::minutes(15),
            signed_in_at: None,
        };
        let app = HttpApp::builder(fixture_metrics())
            .routes(markets_routes(use_cases))
            .authentication(
                Arc::new(FixedTokens::new().with(TOKEN, principal)),
                Arc::new(FixedClock::new(NOW)),
            )
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self {
            instruments,
            app,
            client,
        }
    }

    async fn get(&self, path: &str) -> TestResponse {
        let request =
            TestRequest::new("GET", path).header("authorization", &format!("Bearer {TOKEN}"));
        self.client.send(request).await
    }

    async fn list(&self, query: &str) -> TestResponse {
        self.get(&format!("/api/v1/instruments{query}")).await
    }

    async fn read(&self, id: &str) -> TestResponse {
        self.get(&format!("/api/v1/instruments/{id}")).await
    }

    /// The symbols of every page of `limit` instruments the query keeps, followed through
    /// `next` to the last.
    async fn pages(&self, query: &str, limit: usize) -> Vec<Vec<String>> {
        let mut pages = Vec::new();
        let mut page_query = format!("?limit={limit}{query}");
        loop {
            let response = self.list(&page_query).await;
            assert_eq!(response.status, 200, "{}", response.json());
            let data = &response.json()["data"];
            pages.push(symbols(&data["items"]));
            match data["next"].as_str() {
                Some(next) => page_query = format!("?limit={limit}{query}&after={next}"),
                None => return pages,
            }
        }
    }
}

fn bitcoin() -> Instrument {
    sample("BTC-USD", "Bitcoin", InstrumentClass::Crypto)
}

fn ecopetrol() -> Instrument {
    sample("ECOPETROL", "Ecopetrol", InstrumentClass::Stocks)
}

/// Five instruments of both classes, given out of the order of their names, each name one word.
fn catalog() -> Vec<Instrument> {
    vec![
        sample("SOL-USD", "Solana", InstrumentClass::Crypto),
        ecopetrol(),
        bitcoin(),
        sample("NUTRESA", "Nutresa", InstrumentClass::Stocks),
        sample("ETH-USD", "Ethereum", InstrumentClass::Crypto),
    ]
}

fn symbols(items: &Value) -> Vec<String> {
    let items = items.as_array().unwrap();
    let symbol = |item: &Value| item["symbol"].as_str().unwrap().to_owned();
    items.iter().map(symbol).collect()
}

fn assert_fields(response: &TestResponse, fields: &Value) {
    assert_error(response, 422, "VALIDATION_FAILED");
    assert_eq!(response.json()["error"]["fields"], *fields);
}

#[tokio::test]
async fn the_list_answers_each_instrument_in_camel_case_and_no_next_on_its_last_page() {
    let bitcoin = bitcoin();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin.clone(), ecopetrol()]));

    let response = fixture.list("").await;

    assert_eq!(response.status, 200, "{}", response.json());
    assert_eq!(response.json()["data"]["next"], Value::Null);
    assert_eq!(
        response.json()["data"]["items"][0],
        json!({
            "id": bitcoin.id.to_string(),
            "symbol": "BTC-USD",
            "name": "Bitcoin",
            "class": "crypto",
            "currency": "USD",
        })
    );
    assert_eq!(
        symbols(&response.json()["data"]["items"]),
        ["BTC-USD", "ECOPETROL"]
    );
}

#[tokio::test]
async fn the_pages_followed_through_next_give_every_instrument_once_in_the_order_of_names() {
    let fixture = Fixture::with(FakeInstruments::with(catalog()));

    let pages = fixture.pages("", 2).await;

    assert_eq!(
        pages,
        [
            vec!["BTC-USD", "ECOPETROL"],
            vec!["ETH-USD", "NUTRESA"],
            vec!["SOL-USD"],
        ]
    );
}

#[tokio::test]
async fn twenty_instruments_make_a_page_when_the_limit_is_left_out() {
    let coin = |index: usize| {
        let name = format!("Coin{}", char::from(b'a' + u8::try_from(index).unwrap()));
        sample(&format!("C{index}"), &name, InstrumentClass::Crypto)
    };
    let fixture = Fixture::with(FakeInstruments::with((0..21).map(coin)));

    let response = fixture.list("").await;

    assert_eq!(
        response.json()["data"]["items"].as_array().unwrap().len(),
        20
    );
    assert!(response.json()["data"]["next"].is_string());
}

#[tokio::test]
async fn the_class_and_the_text_keep_their_instruments_page_after_page() {
    let fixture = Fixture::with(FakeInstruments::with(catalog()));

    for (query, expected) in [
        ("&class=stocks", vec!["ECOPETROL", "NUTRESA"]),
        ("&class=crypto", vec!["BTC-USD", "ETH-USD", "SOL-USD"]),
        ("&q=%20coin%20", vec!["BTC-USD"]),
        ("&q=eth-", vec!["ETH-USD"]),
        ("&class=stocks&q=E", vec!["ECOPETROL", "NUTRESA"]),
        ("&class=crypto&q=petrol", vec![]),
    ] {
        let pages = fixture.pages(query, 1).await;

        assert_eq!(pages.concat(), expected, "{query}");
    }
}

#[tokio::test]
async fn an_after_that_names_no_instrument_answers_an_empty_page() {
    let fixture = Fixture::with(FakeInstruments::with(catalog()));

    let response = fixture.list(&format!("?after={UNKNOWN_ID}")).await;

    assert_eq!(response.status, 200, "{}", response.json());
    assert_eq!(
        response.json()["data"],
        json!({ "items": [], "next": null })
    );
}

#[tokio::test]
async fn each_parameter_that_breaks_its_rule_is_named_at_once() {
    let fixture = Fixture::with(FakeInstruments::with(catalog()));
    let upper = UNKNOWN_ID.to_uppercase();
    let long = "a".repeat(65);

    for (query, fields) in [
        ("?limit=0".to_owned(), json!({ "limit": [IS_NOT_VALID] })),
        ("?limit=51".to_owned(), json!({ "limit": [IS_NOT_VALID] })),
        ("?limit=ten".to_owned(), json!({ "limit": [IS_NOT_VALID] })),
        ("?after=".to_owned(), json!({ "after": [IS_NOT_VALID] })),
        (
            "?after=somewhere".to_owned(),
            json!({ "after": [IS_NOT_VALID] }),
        ),
        (
            format!("?after={upper}"),
            json!({ "after": [IS_NOT_VALID] }),
        ),
        (
            "?class=bonds".to_owned(),
            json!({ "class": [IS_NOT_ACCEPTED] }),
        ),
        (
            "?class=Crypto".to_owned(),
            json!({ "class": [IS_NOT_ACCEPTED] }),
        ),
        ("?q=".to_owned(), json!({ "q": [IS_NOT_VALID] })),
        ("?q=%20%20".to_owned(), json!({ "q": [IS_NOT_VALID] })),
        (format!("?q={long}"), json!({ "q": [IS_NOT_VALID] })),
        ("?q=bit%07coin".to_owned(), json!({ "q": [IS_NOT_VALID] })),
        (
            "?limit=0&after=somewhere&class=bonds&q=%20".to_owned(),
            json!({
                "after": [IS_NOT_VALID],
                "class": [IS_NOT_ACCEPTED],
                "limit": [IS_NOT_VALID],
                "q": [IS_NOT_VALID],
            }),
        ),
    ] {
        let response = fixture.list(&query).await;

        assert_fields(&response, &fields);
        let body = String::from_utf8_lossy(response.bytes()).into_owned();
        assert!(
            !body.contains("somewhere") && !body.contains("bonds"),
            "{body}"
        );
    }
    for query in ["?color=blue", "?class=crypto&class=stocks"] {
        let response = fixture.list(query).await;

        assert_error(&response, 400, "MALFORMED_REQUEST");
    }
}

#[tokio::test]
async fn the_read_answers_the_instrument_of_its_id() {
    let bitcoin = bitcoin();
    let id = bitcoin.id.to_string();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin, ecopetrol()]));

    let response = fixture.read(&id).await;

    assert_eq!(response.status, 200, "{}", response.json());
    assert_eq!(
        response.json()["data"],
        json!({
            "id": id,
            "symbol": "BTC-USD",
            "name": "Bitcoin",
            "class": "crypto",
            "currency": "USD",
        })
    );
}

#[tokio::test]
async fn an_unknown_or_delisted_id_answers_instrument_not_found() {
    let delisted = ecopetrol();
    let delisted_id = delisted.id.to_string();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin()]).and_delisted([delisted]));

    for id in [UNKNOWN_ID, &delisted_id] {
        let response = fixture.read(id).await;

        assert_error(&response, 404, "INSTRUMENT_NOT_FOUND");
    }
}

#[tokio::test]
async fn a_path_whose_id_is_no_id_answers_route_not_found() {
    let fixture = Fixture::with(FakeInstruments::with([bitcoin()]));

    for id in ["not-an-id".to_owned(), UNKNOWN_ID.to_uppercase()] {
        let response = fixture.read(&id).await;

        assert_error(&response, 404, "ROUTE_NOT_FOUND");
    }
}

#[tokio::test]
async fn an_outage_answers_markets_unavailable_on_each_route() {
    let bitcoin = bitcoin();
    let id = bitcoin.id.to_string();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin]));
    fixture.instruments.outage.set(true);

    for response in [fixture.list("").await, fixture.read(&id).await] {
        assert_error(&response, 503, "MARKETS_UNAVAILABLE");
    }
}

#[tokio::test]
async fn each_route_answers_unauthenticated_without_a_token() {
    let fixture = Fixture::with(FakeInstruments::with([bitcoin()]));

    for path in [
        "/api/v1/instruments".to_owned(),
        format!("/api/v1/instruments/{UNKNOWN_ID}"),
    ] {
        let response = fixture.client.send(TestRequest::new("GET", &path)).await;

        assert_error(&response, 401, "UNAUTHENTICATED");
    }
}

fn codes_and_statuses(document: &OpenApi, path: &str) -> Value {
    let operation = document
        .paths
        .get_path_operation(path, HttpMethod::Get)
        .unwrap();
    let extensions = operation.extensions.as_ref().unwrap();
    let statuses: Vec<&String> = operation.responses.responses.keys().collect();
    json!({
        "codes": extensions.get("x-error-codes"),
        "tag": operation.tags,
        "statuses": statuses,
    })
}

#[test]
fn each_route_lists_its_codes_and_documents_their_statuses() {
    let fixture = Fixture::with(FakeInstruments::default());
    let document = fixture.app.openapi();

    assert_eq!(
        codes_and_statuses(document, "/api/v1/instruments"),
        json!({
            "codes": [
                "MARKETS_UNAVAILABLE",
                "PERMISSION_DENIED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED",
            ],
            "tag": ["markets"],
            "statuses": ["200", "401", "403", "422", "503"],
        })
    );
    assert_eq!(
        codes_and_statuses(document, "/api/v1/instruments/{instrumentId}"),
        json!({
            "codes": [
                "INSTRUMENT_NOT_FOUND",
                "MARKETS_UNAVAILABLE",
                "PERMISSION_DENIED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
            ],
            "tag": ["markets"],
            "statuses": ["200", "401", "403", "404", "503"],
        })
    );
    assert_eq!(metadata_problems(document), Vec::<String>::new());
}

#[test]
fn each_route_needs_the_permission_to_read_markets() {
    let fixture = Fixture::with(FakeInstruments::default());
    let document = serde_json::to_value(fixture.app.openapi()).unwrap();

    let mut operations = 0;
    for (path, methods) in document["paths"].as_object().unwrap() {
        for (method, operation) in methods.as_object().unwrap() {
            if operation["tags"] != json!(["markets"]) {
                continue;
            }
            assert_eq!(operation["x-permission"], "markets:read", "{method} {path}");
            operations += 1;
        }
    }
    assert_eq!(operations, 2);
    let instrument = &document["components"]["schemas"]["Instruments"];
    assert_eq!(
        instrument["properties"]["items"]["items"]["$ref"],
        "#/components/schemas/Instrument"
    );
}
