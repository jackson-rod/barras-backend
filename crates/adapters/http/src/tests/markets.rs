//! The routes of the catalog of instruments (BAR-33 plan R5, R6, R11, S5, S9), over the markets
//! module's use cases on its fake: each answers its shape in camelCase, the pages followed through
//! `next` give every instrument once, a query that breaks a rule names every parameter it breaks at
//! once, each of the module's codes answers its status, and each operation lists its codes and the
//! permission it needs. And those of Mercados (BAR-32 spec §3.7, §3.8): each instrument with its quote
//! and its sparkline, the most traded, an instrument's page,
//! and its chart, whose largest answer stays under 64 KB compressed. And the person's favourites
//! (§3.12): starred, listed and removed, each person's their own. And the trends (§3.11): the same
//! list for everyone, whose plan decides how much of it is seen, and the trend of an instrument's page,
//! with its history for Pro (BAR-56 plan R7).

use std::sync::Arc;

use barras_kernel::{
    Entitlements, FixedClock, FixedTokens, Plan, Principal, Role, SessionId, UserId,
};
use barras_markets::application::{
    GetBars, GetInstrument, GetMarket, GetTrendHistory, ListFavorites, ListInstruments,
    ListMarkets, ListPopular, ListTrends, StarInstrument, UnstarInstrument,
};
use barras_markets::domain::bar::{Bar, BarFigures, InstrumentBar};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::instrument::Instrument;
use barras_markets::domain::instrument_class::InstrumentClass;
use barras_markets::domain::market_headline::MarketHeadline;
use barras_markets::domain::market_listing::{Attribution, SourceAttributions};
use barras_markets::domain::market_number::{MarketNumber, MarketPrice};
use barras_markets::domain::onboarding_code::OnboardingCode;
use barras_markets::domain::trend::{RankedInstrument, TrendRanking, TrendReason};
use barras_markets::ports::{BarStore, InstrumentStore, MarketStore, QuoteStore, TrendStore};
use barras_markets::testing::{
    FAKE_SOURCE, FakeFavorites, FakeInstruments, FakeLatestHeadlines, FakeMarkets, sample,
    sample_bar, sample_headline, sample_quote,
};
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

/// The token of another person, on Pro.
const PRO_TOKEN: &str = "token-of-a-person-on-pro";

/// The session the token names.
const SESSION: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000001";

/// An id that names no instrument.
const UNKNOWN_ID: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b";

/// The time of the fixture's clock.
const NOW: OffsetDateTime = datetime!(2026-12-21 17:00 UTC);

/// Whom the prices of the fake catalog are owed to.
pub(super) const OWED: Attribution = Attribution {
    source: "Bitstamp",
    text: "Market data by Bitstamp",
    link: "https://www.bitstamp.net",
};

/// The path of the trends.
const TRENDS: &str = "/api/v1/trends";

/// The path of the person's favourites.
const FAVORITES: &str = "/api/v1/me/favorites";

const IS_NOT_VALID: &str = "is not valid";
const IS_NOT_ACCEPTED: &str = "is not one of the accepted values";

/// The app of the markets routes over the fake catalog, which a test steers.
struct Fixture {
    instruments: Arc<FakeInstruments>,
    markets: Arc<FakeMarkets>,
    favorites: Arc<FakeFavorites>,
    headlines: Arc<FakeLatestHeadlines>,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    fn with(instruments: FakeInstruments) -> Self {
        let markets = Arc::new(FakeMarkets::of(instruments));
        let favorites = Arc::new(FakeFavorites::over(Arc::clone(&markets)));
        let headlines = Arc::new(FakeLatestHeadlines::default());
        let priced: Arc<dyn MarketStore> = markets.clone();
        let instruments = Arc::clone(&markets.instruments);
        let store: Arc<dyn InstrumentStore> = instruments.clone();
        let use_cases = MarketsUseCases {
            list_instruments: ListInstruments {
                instruments: Arc::clone(&store),
            },
            get_instrument: GetInstrument { instruments: store },
            list_markets: ListMarkets {
                markets: Arc::clone(&priced),
            },
            list_popular: ListPopular {
                markets: Arc::clone(&priced),
                clock: Arc::new(FixedClock::new(NOW)),
            },
            list_trends: ListTrends {
                trends: markets.clone(),
                attributions: SourceAttributions(vec![(FAKE_SOURCE, OWED)]),
                clock: Arc::new(FixedClock::new(NOW)),
            },
            get_trend_history: GetTrendHistory {
                trends: markets.clone(),
                clock: Arc::new(FixedClock::new(NOW)),
            },
            get_market: GetMarket {
                markets: priced,
                favorites: favorites.clone(),
                headlines: headlines.clone(),
                attributions: SourceAttributions(vec![(FAKE_SOURCE, OWED)]),
                clock: Arc::new(FixedClock::new(NOW)),
            },
            get_bars: GetBars {
                bars: markets.bars.clone(),
                clock: Arc::new(FixedClock::new(NOW)),
            },
            list_favorites: ListFavorites {
                favorites: favorites.clone(),
            },
            star_instrument: StarInstrument {
                favorites: favorites.clone(),
                clock: Arc::new(FixedClock::new(NOW)),
            },
            unstar_instrument: UnstarInstrument {
                favorites: favorites.clone(),
            },
        };
        let principal = Principal {
            user_id: UserId::generate(),
            session_id: SessionId::parse(SESSION).unwrap(),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: NOW + Duration::minutes(15),
            signed_in_at: None,
        };
        let on_pro = Principal {
            user_id: UserId::generate(),
            entitlements: Entitlements::new(Plan::Pro, None),
            ..principal
        };
        let tokens = FixedTokens::new()
            .with(TOKEN, principal)
            .with(PRO_TOKEN, on_pro);
        let app = HttpApp::builder(fixture_metrics())
            .routes(markets_routes(use_cases))
            .authentication(Arc::new(tokens), Arc::new(FixedClock::new(NOW)))
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self {
            instruments,
            markets,
            favorites,
            headlines,
            app,
            client,
        }
    }

    async fn get(&self, path: &str) -> TestResponse {
        self.send("GET", TOKEN, path).await
    }

    async fn send(&self, method: &str, token: &str, path: &str) -> TestResponse {
        let request =
            TestRequest::new(method, path).header("authorization", &format!("Bearer {token}"));
        self.client.send(request).await
    }

    async fn chart(&self, token: &str, id: &str, query: &str) -> TestResponse {
        let path = format!("/api/v1/markets/{id}/bars{query}");
        let request = TestRequest::new("GET", &path)
            .header("authorization", &format!("Bearer {token}"))
            .header("accept-encoding", "gzip");
        self.client.send(request).await
    }

    async fn trend_history(&self, token: &str, id: &str, query: &str) -> TestResponse {
        let path = format!("/api/v1/markets/{id}/trend-history{query}");
        self.send("GET", token, &path).await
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

/// Bitcoin, which onboarding names `btc`.
fn bitcoin() -> Instrument {
    Instrument {
        onboarding_code: Some(OnboardingCode::new("btc").unwrap()),
        ..sample("BTC-USD", "Bitcoin", InstrumentClass::Crypto)
    }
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
            "onboardingCode": "btc",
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
            "onboardingCode": "btc",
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
    fixture.markets.bars.outage.set(true);
    fixture.favorites.outage.set(true);
    let favorite = format!("{FAVORITES}/{id}");

    for response in [
        fixture.list("").await,
        fixture.read(&id).await,
        fixture.get("/api/v1/markets").await,
        fixture.get("/api/v1/markets/popular").await,
        fixture.get(&format!("/api/v1/markets/{id}")).await,
        fixture.chart(TOKEN, &id, "?range=day").await,
        fixture.chart(PRO_TOKEN, &id, "?range=all").await,
        fixture.trend_history(PRO_TOKEN, &id, "?range=week").await,
        fixture.get(TRENDS).await,
        fixture.get(FAVORITES).await,
        fixture.send("PUT", TOKEN, &favorite).await,
        fixture.send("DELETE", TOKEN, &favorite).await,
    ] {
        assert_error(&response, 503, "MARKETS_UNAVAILABLE");
    }
}

#[tokio::test]
async fn each_route_answers_unauthenticated_without_a_token() {
    let fixture = Fixture::with(FakeInstruments::with([bitcoin()]));

    let favorite = format!("{FAVORITES}/{UNKNOWN_ID}");
    for (method, path) in [
        ("GET", "/api/v1/instruments".to_owned()),
        ("GET", format!("/api/v1/instruments/{UNKNOWN_ID}")),
        ("GET", "/api/v1/markets".to_owned()),
        ("GET", "/api/v1/markets/popular".to_owned()),
        ("GET", format!("/api/v1/markets/{UNKNOWN_ID}")),
        (
            "GET",
            format!("/api/v1/markets/{UNKNOWN_ID}/bars?range=day"),
        ),
        (
            "GET",
            format!("/api/v1/markets/{UNKNOWN_ID}/trend-history?range=week"),
        ),
        ("GET", TRENDS.to_owned()),
        ("GET", FAVORITES.to_owned()),
        ("PUT", favorite.clone()),
        ("DELETE", favorite),
    ] {
        let response = fixture.client.send(TestRequest::new(method, &path)).await;

        assert_error(&response, 401, "UNAUTHENTICATED");
    }
}

fn codes_and_statuses(document: &OpenApi, path: &str) -> Value {
    codes_and_statuses_of(document, HttpMethod::Get, path)
}

fn codes_and_statuses_of(document: &OpenApi, method: HttpMethod, path: &str) -> Value {
    let operation = document.paths.get_path_operation(path, method).unwrap();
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
            "codes": ["MARKETS_UNAVAILABLE", "PERMISSION_DENIED", "RATE_LIMITED", "TOKEN_EXPIRED", "UNAUTHENTICATED", "VALIDATION_FAILED"],
            "tag": ["markets"],
            "statuses": ["200", "401", "403", "422", "429", "503"],
        })
    );
    assert_eq!(
        codes_and_statuses(document, "/api/v1/instruments/{instrumentId}"),
        json!({
            "codes": ["INSTRUMENT_NOT_FOUND", "MARKETS_UNAVAILABLE", "PERMISSION_DENIED", "RATE_LIMITED", "TOKEN_EXPIRED", "UNAUTHENTICATED"],
            "tag": ["markets"],
            "statuses": ["200", "401", "403", "404", "429", "503"],
        })
    );
    assert_eq!(
        codes_and_statuses(document, "/api/v1/markets"),
        codes_and_statuses(document, "/api/v1/instruments"),
    );
    assert_eq!(
        codes_and_statuses(document, "/api/v1/markets/popular"),
        json!({
            "codes": ["MARKETS_UNAVAILABLE", "PERMISSION_DENIED", "RATE_LIMITED", "TOKEN_EXPIRED", "UNAUTHENTICATED"],
            "tag": ["markets"],
            "statuses": ["200", "401", "403", "429", "503"],
        })
    );
    assert_eq!(
        codes_and_statuses(document, "/api/v1/markets/{instrumentId}"),
        codes_and_statuses(document, "/api/v1/instruments/{instrumentId}"),
    );
    assert_eq!(
        codes_and_statuses(document, "/api/v1/markets/{instrumentId}/bars"),
        json!({
            "codes": ["INSTRUMENT_NOT_FOUND", "MARKETS_UNAVAILABLE", "PERMISSION_DENIED", "PLAN_REQUIRED", "RATE_LIMITED", "TOKEN_EXPIRED", "UNAUTHENTICATED", "VALIDATION_FAILED"],
            "tag": ["markets"],
            "statuses": ["200", "401", "403", "404", "422", "429", "503"],
        })
    );
    assert_eq!(
        codes_and_statuses(document, "/api/v1/markets/{instrumentId}/trend-history"),
        codes_and_statuses(document, "/api/v1/markets/{instrumentId}/bars"),
    );
    let popular = codes_and_statuses(document, "/api/v1/markets/popular");
    assert_eq!(codes_and_statuses(document, FAVORITES), popular);
    assert_eq!(codes_and_statuses(document, TRENDS), popular);
    let favorite = "/api/v1/me/favorites/{instrumentId}";
    assert_eq!(
        codes_and_statuses_of(document, HttpMethod::Delete, favorite),
        popular
    );
    assert_eq!(
        codes_and_statuses_of(document, HttpMethod::Put, favorite),
        json!({
            "codes": ["FAVORITE_LIMIT_REACHED", "INSTRUMENT_NOT_FOUND", "MARKETS_UNAVAILABLE", "PERMISSION_DENIED", "RATE_LIMITED", "TOKEN_EXPIRED", "UNAUTHENTICATED"],
            "tag": ["markets"],
            "statuses": ["200", "401", "403", "404", "409", "429", "503"],
        })
    );
    assert_eq!(metadata_problems(document), Vec::<String>::new());
}

#[test]
fn a_read_needs_the_permission_to_read_markets_and_a_star_the_one_to_write_them() {
    let fixture = Fixture::with(FakeInstruments::default());
    let document = serde_json::to_value(fixture.app.openapi()).unwrap();

    let mut operations = 0;
    for (path, methods) in document["paths"].as_object().unwrap() {
        for (method, operation) in methods.as_object().unwrap() {
            if operation["tags"] != json!(["markets"]) {
                continue;
            }
            let permission = match method.as_str() {
                "get" => "markets:read",
                _ => "markets:write",
            };
            assert_eq!(operation["x-permission"], permission, "{method} {path}");
            operations += 1;
        }
    }
    assert_eq!(operations, 11);
    let instrument = &document["components"]["schemas"]["Instruments"];
    assert_eq!(
        instrument["properties"]["items"]["items"]["$ref"],
        "#/components/schemas/Instrument"
    );
}

/// A sample's quote as a route writes it.
pub(super) fn quote_of(price: &str) -> Value {
    json!({
        "price": price,
        "currency": "USD",
        "change24h": "1.00",
        "high24h": "1000",
        "low24h": "1",
        "volume24h": "10",
        "quoteVolume24h": "500",
        "at": "2026-12-21T17:00:00.000Z",
    })
}

pub(super) fn instrument_of(instrument: &Instrument) -> Value {
    json!({
        "id": instrument.id.to_string(),
        "symbol": instrument.symbol.as_str(),
        "name": instrument.name,
        "class": "crypto",
        "currency": "USD",
        "onboardingCode": instrument.onboarding_code.as_ref().map(OnboardingCode::as_str),
    })
}

#[tokio::test]
async fn a_listing_answers_its_instrument_its_quote_and_its_sparkline() {
    let bitcoin = bitcoin();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin.clone(), ecopetrol()]));
    let quote = sample_quote(bitcoin.id, 88_250, NOW);
    fixture.markets.quotes.save(&[quote]).await.unwrap();
    let hour = |back| InstrumentBar {
        instrument: bitcoin.id,
        bar: sample_bar(BarInterval::Hour, NOW - Duration::hours(back)),
    };
    fixture
        .markets
        .bars
        .save(&[hour(1), hour(0)])
        .await
        .unwrap();

    let list = fixture.get("/api/v1/markets").await.json();
    let popular = fixture.get("/api/v1/markets/popular").await.json();

    let listing = json!({
        "instrument": instrument_of(&bitcoin),
        "delistedAt": null,
        "quote": quote_of("88250"),
        "sparkline": ["17", "18"],
    });
    assert_eq!(list["data"]["items"][0], listing);
    let stock = &list["data"]["items"][1];
    assert_eq!(stock["instrument"]["symbol"], "ECOPETROL");
    assert_eq!(
        (&stock["quote"], &stock["sparkline"]),
        (&Value::Null, &json!([]))
    );
    assert_eq!(list["data"]["next"], Value::Null);
    assert_eq!(popular["data"], json!({ "items": [listing] }));
}

#[tokio::test]
async fn a_page_of_mercados_holds_50_and_its_query_is_the_catalogs() {
    let coin = |index| sample(&format!("C{index}"), "Coin", InstrumentClass::Crypto);
    let fixture = Fixture::with(FakeInstruments::with(
        (0..51).map(coin).chain([ecopetrol()]),
    ));

    let first = fixture.get("/api/v1/markets").await.json();
    let next = first["data"]["next"].as_str().unwrap();
    let last = fixture
        .get(&format!("/api/v1/markets?after={next}"))
        .await
        .json();
    let two = fixture.get("/api/v1/markets?limit=2").await.json();
    let stocks = fixture
        .get("/api/v1/markets?class=stocks&q=eco")
        .await
        .json();
    let refused = fixture
        .get("/api/v1/markets?limit=51&after=x&class=bonds&q=%20")
        .await;

    let held = |page: &Value| page["data"]["items"].as_array().unwrap().len();
    assert_eq!((held(&first), held(&last), held(&two)), (50, 2, 2));
    assert_eq!(last["data"]["next"], Value::Null);
    assert_eq!(held(&stocks), 1);
    assert_fields(
        &refused,
        &json!({
            "after": [IS_NOT_VALID],
            "class": [IS_NOT_ACCEPTED],
            "limit": [IS_NOT_VALID],
            "q": [IS_NOT_VALID],
        }),
    );
}

#[tokio::test]
async fn an_instruments_page_says_whom_its_prices_are_owed_to_and_when_it_was_delisted() {
    let (bitcoin, stock) = (bitcoin(), ecopetrol());
    let gone = sample("DOGE-USD", "Dogecoin", InstrumentClass::Crypto);
    let catalog = FakeInstruments::with([bitcoin.clone(), stock.clone()]);
    let fixture = Fixture::with(catalog.and_delisted([gone.clone()]));
    let quote = sample_quote(bitcoin.id, 88_250, NOW);
    fixture.markets.quotes.save(&[quote]).await.unwrap();
    let page = async |id: &str| fixture.get(&format!("/api/v1/markets/{id}")).await;
    let owed = json!([{
        "source": "Bitstamp",
        "text": "Market data by Bitstamp",
        "link": "https://www.bitstamp.net",
    }]);

    assert_eq!(
        page(&bitcoin.id.to_string()).await.json()["data"],
        json!({
            "instrument": instrument_of(&bitcoin),
            "delistedAt": null,
            "quote": quote_of("88250"),
            "trend": null,
            "favorite": false,
            "headlines": [],
            "sources": owed,
        })
    );
    assert_eq!(
        page(&gone.id.to_string()).await.json()["data"],
        json!({
            "instrument": instrument_of(&gone),
            "delistedAt": "1970-01-01T00:00:00.000Z",
            "quote": null,
            "trend": null,
            "favorite": false,
            "headlines": [],
            "sources": owed,
        })
    );
    let stock = page(&stock.id.to_string()).await.json();
    assert_eq!(stock["data"]["sources"], json!([]));
    assert_error(&page(UNKNOWN_ID).await, 404, "INSTRUMENT_NOT_FOUND");
    assert_error(&page("BTC-USD").await, 404, "ROUTE_NOT_FOUND");
}

#[tokio::test]
async fn an_instruments_page_shows_its_newest_headlines_and_credits_their_source() {
    let stock = ecopetrol();
    let path = format!("/api/v1/markets/{}", stock.id);
    let fixture = Fixture::with(FakeInstruments::with([stock.clone()]));
    let unsectioned = MarketHeadline {
        section: None,
        ..sample_headline("Uno", 1)
    };
    let published = vec![unsectioned, sample_headline("Dos", 2)];
    fixture.headlines.publish(stock.id, published);

    let page = fixture.get(&path).await.json();

    assert_eq!(
        page["data"]["headlines"],
        json!([
            {
                "title": "Dos",
                "link": "https://www.elespectador.com/economia/2/",
                "publishedAt": "1970-01-01T00:02:00.000Z",
                "section": "economia",
                "source": "El Espectador",
            },
            {
                "title": "Uno",
                "link": "https://www.elespectador.com/economia/1/",
                "publishedAt": "1970-01-01T00:01:00.000Z",
                "section": null,
                "source": "El Espectador",
            },
        ])
    );
    assert_eq!(
        page["data"]["sources"],
        json!([{
            "source": "El Espectador",
            "text": "Fuente: El Espectador",
            "link": "https://www.elespectador.com/",
        }])
    );
    fixture.headlines.outage.set(true);
    assert_error(&fixture.get(&path).await, 503, "MARKETS_UNAVAILABLE");
}

#[tokio::test]
async fn a_star_joins_the_persons_own_favourites_until_it_is_removed() {
    let (bitcoin, stock) = (bitcoin(), ecopetrol());
    let gone = sample("DOGE-USD", "Dogecoin", InstrumentClass::Crypto);
    let catalog = FakeInstruments::with([bitcoin.clone(), stock]);
    let fixture = Fixture::with(catalog.and_delisted([gone.clone()]));
    let quote = sample_quote(bitcoin.id, 88_250, NOW);
    fixture.markets.quotes.save(&[quote]).await.unwrap();
    let path = format!("{FAVORITES}/{}", bitcoin.id);
    let page = format!("/api/v1/markets/{}", bitcoin.id);

    for _ in 0..2 {
        let starred = fixture.send("PUT", TOKEN, &path).await;
        assert_eq!(
            (starred.status, &starred.json()["data"]),
            (200, &json!(null))
        );
    }
    let favorites = fixture.get(FAVORITES).await.json();
    assert_eq!(
        favorites["data"],
        json!({
            "items": [{
                "instrument": instrument_of(&bitcoin),
                "delistedAt": null,
                "quote": quote_of("88250"),
                "sparkline": [],
            }],
        })
    );
    assert_eq!(fixture.get(&page).await.json()["data"]["favorite"], true);
    let others = fixture.send("GET", PRO_TOKEN, FAVORITES).await.json();
    assert_eq!(others["data"], json!({ "items": [] }));
    let others = fixture.send("GET", PRO_TOKEN, &page).await.json();
    assert_eq!(others["data"]["favorite"], false);

    for _ in 0..2 {
        let removed = fixture.send("DELETE", TOKEN, &path).await;
        assert_eq!(
            (removed.status, &removed.json()["data"]),
            (200, &json!(null))
        );
    }
    let favorites = fixture.get(FAVORITES).await.json();
    assert_eq!(favorites["data"], json!({ "items": [] }));

    for id in [gone.id.to_string(), UNKNOWN_ID.to_owned()] {
        let refused = fixture
            .send("PUT", TOKEN, &format!("{FAVORITES}/{id}"))
            .await;
        assert_error(&refused, 404, "INSTRUMENT_NOT_FOUND");
    }
}

#[tokio::test]
async fn the_51st_star_answers_favorite_limit_reached() {
    let coin = |index| sample(&format!("C{index}"), "Coin", InstrumentClass::Crypto);
    let coins: Vec<_> = (0..51).map(coin).collect();
    let fixture = Fixture::with(FakeInstruments::with(coins.clone()));

    let mut answers = Vec::new();
    for coin in &coins {
        let path = format!("{FAVORITES}/{}", coin.id);
        answers.push(fixture.send("PUT", TOKEN, &path).await);
    }

    let last = answers.pop().unwrap();
    assert!(answers.iter().all(|answer| answer.status == 200));
    assert_error(&last, 409, "FAVORITE_LIMIT_REACHED");
}

#[tokio::test]
async fn a_chart_answers_its_currency_its_interval_and_every_bar_of_its_range() {
    let bitcoin = bitcoin();
    let id = bitcoin.id.to_string();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin.clone()]));
    let at = |interval, start| InstrumentBar {
        instrument: bitcoin.id,
        bar: sample_bar(interval, start),
    };
    let bars = [
        at(BarInterval::Hour, NOW - Duration::days(7)),
        at(BarInterval::Hour, NOW - Duration::hours(1)),
        at(BarInterval::Hour, NOW),
        at(BarInterval::Minute, NOW),
    ];
    fixture.markets.bars.save(&bars).await.unwrap();

    let week = fixture.chart(TOKEN, &id, "?range=week").await;

    let price = |price: &str, start: &str| {
        json!({
            "startsAt": start,
            "open": price,
            "high": price,
            "low": price,
            "close": price,
            "volume": "1",
        })
    };
    assert_eq!(
        week.json()["data"],
        json!({
            "currency": "USD",
            "interval": "1h",
            "bars": [
                price("17", "2026-12-21T16:00:00.000Z"),
                price("18", "2026-12-21T17:00:00.000Z"),
            ],
        })
    );
}

#[tokio::test]
async fn lite_is_refused_the_year_everything_and_a_past_month_of_any_id_and_pro_sees_them() {
    let gone = bitcoin();
    let id = gone.id.to_string();
    let fixture = Fixture::with(FakeInstruments::default().and_delisted([gone]));

    for (range, interval) in [
        ("day", "1m"),
        ("week", "1h"),
        ("month", "1h"),
        ("month&before=2025-03-15", "1h"),
        ("year", "1d"),
        ("all", "1d"),
    ] {
        let query = format!("?range={range}");
        let seen = fixture.chart(PRO_TOKEN, &id, &query).await.json();
        assert_eq!(seen["data"]["interval"], interval, "{seen}");
        let unknown = fixture.chart(PRO_TOKEN, UNKNOWN_ID, &query).await;
        assert_error(&unknown, 404, "INSTRUMENT_NOT_FOUND");
    }
    for query in [
        "?range=year",
        "?range=all",
        "?range=month&before=2025-03-15",
        // The plan is judged before the day.
        "?range=month&before=2000-01-01",
    ] {
        for id in [id.as_str(), UNKNOWN_ID] {
            let refused = fixture.chart(TOKEN, id, query).await;
            assert_error(&refused, 403, "PLAN_REQUIRED");
        }
    }
    for query in ["?range=day", "?range=week", "?range=month"] {
        assert_eq!(fixture.chart(TOKEN, &id, query).await.status, 200);
    }
}

#[tokio::test]
async fn a_range_missing_or_unknown_is_refused() {
    let fixture = Fixture::with(FakeInstruments::default());

    for (query, message) in [
        ("", "is required"),
        ("?range=decade", IS_NOT_ACCEPTED),
        ("?range=Day", IS_NOT_ACCEPTED),
    ] {
        let refused = fixture.chart(TOKEN, UNKNOWN_ID, query).await;
        assert_fields(&refused, &json!({ "range": [message] }));
    }
}

#[tokio::test]
async fn a_before_that_is_no_day_it_may_be_or_comes_with_another_range_is_refused() {
    let bitcoin = bitcoin();
    let id = bitcoin.id.to_string();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin]));

    for (query, fields) in [
        (
            "month&before=2026-12-23",
            json!({ "before": [IS_NOT_VALID] }),
        ),
        (
            "month&before=2024-12-20",
            json!({ "before": [IS_NOT_VALID] }),
        ),
        (
            "month&before=2026-3-15",
            json!({ "before": [IS_NOT_VALID] }),
        ),
        ("month&before=", json!({ "before": [IS_NOT_VALID] })),
        (
            "week&before=2026-03-15",
            json!({ "before": [IS_NOT_ACCEPTED] }),
        ),
        (
            "all&before=2026-03-15",
            json!({ "before": [IS_NOT_ACCEPTED] }),
        ),
        (
            "decade&before=soon",
            json!({ "before": [IS_NOT_VALID], "range": [IS_NOT_ACCEPTED] }),
        ),
    ] {
        let query = format!("?range={query}");
        assert_fields(&fixture.chart(PRO_TOKEN, &id, &query).await, &fields);
    }
    for day in ["2026-12-22", "2024-12-21"] {
        let query = format!("?range=month&before={day}");
        assert_eq!(fixture.chart(PRO_TOKEN, &id, &query).await.status, 200);
    }
}

/// The figures of a bar whose price wanders as Bitcoin's does, its numbers as long as Bitstamp writes
/// them: prices in cents and a volume of 8 decimals. `state` makes the numbers, the same in every run.
pub(super) fn busy_figures(cents: &mut i64, state: &mut u64) -> BarFigures {
    let mut up_to = |most: i64| {
        // Knuth's MMIX generator, whose high bits vary enough.
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        i64::try_from(*state >> 33).unwrap() % most
    };
    let open = *cents;
    let close = open + up_to(8_001) - 4_000;
    *cents = close;
    let price = |cents: i64| MarketPrice::parse(&format!("{}.{:02}", cents / 100, cents % 100));
    BarFigures {
        open: price(open).unwrap(),
        high: price(open.max(close) + up_to(2_000)).unwrap(),
        low: price(open.min(close) - up_to(2_000)).unwrap(),
        close: price(close).unwrap(),
        volume: MarketNumber::parse(&format!("{}.{:08}", up_to(12), up_to(100_000_000))).unwrap(),
    }
}

/// A minute of such a price.
fn busy_minute(start: OffsetDateTime, cents: &mut i64, state: &mut u64) -> Bar {
    Bar::new(BarInterval::Minute, start, busy_figures(cents, state)).unwrap()
}

// The largest answer of the API is a day of minutes, which ADR-0014 holds to 64 KB compressed.
#[tokio::test]
async fn a_whole_day_of_the_busiest_instrument_stays_under_64_kb_compressed() {
    let bitcoin = bitcoin();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin.clone()]));
    let (mut cents, mut state) = (8_825_050, 7);
    let bars: Vec<_> = (0..1_440)
        .rev()
        .map(|back| InstrumentBar {
            instrument: bitcoin.id,
            bar: busy_minute(NOW - Duration::minutes(back), &mut cents, &mut state),
        })
        .collect();
    fixture.markets.bars.save(&bars).await.unwrap();

    let day = fixture
        .chart(TOKEN, &bitcoin.id.to_string(), "?range=day")
        .await;

    assert_eq!(
        (day.status, day.header("content-encoding")),
        (200, Some("gzip"))
    );
    let compressed = day.bytes().len();
    println!("a day of minutes is {compressed} bytes in gzip");
    // Over 30 KB, so that the numbers are not ones that compress to nothing.
    assert!((30_000..=64 * 1024).contains(&compressed), "{compressed}");
}

// The largest answer of `all`: 1,000 days, one more of which makes it weeks.
#[tokio::test]
async fn everything_of_the_busiest_instrument_stays_under_64_kb_compressed_by_days_and_by_weeks() {
    let bitcoin = bitcoin();
    let id = bitcoin.id.to_string();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin.clone()]));
    let (mut cents, mut state) = (8_825_050, 7);
    let today = datetime!(2026-12-21 05:00 UTC);
    let mut days = |ago: std::ops::Range<i64>| {
        let day = ago.rev().map(|ago| {
            let start = today - Duration::days(ago);
            let figures = busy_minute(start, &mut cents, &mut state).figures();
            InstrumentBar {
                instrument: bitcoin.id,
                bar: Bar::new(BarInterval::Day, start, figures).unwrap(),
            }
        });
        day.collect::<Vec<_>>()
    };

    for (ago, interval, bars) in [(0..1_000, "1d", 1_000), (1_000..5_610, "1w", 803)] {
        let given = days(ago);
        fixture.markets.bars.save(&given).await.unwrap();
        let all = fixture.chart(PRO_TOKEN, &id, "?range=all").await;

        assert_eq!(all.header("content-encoding"), Some("gzip"));
        let compressed = all.bytes().len();
        println!("{bars} bars of {interval} are {compressed} bytes in gzip");
        assert!((15_000..=64 * 1024).contains(&compressed), "{compressed}");
        let plain = fixture
            .send(
                "GET",
                PRO_TOKEN,
                &format!("/api/v1/markets/{id}/bars?range=all"),
            )
            .await
            .json();
        assert_eq!(plain["data"]["interval"], interval);
        assert_eq!(plain["data"]["bars"].as_array().unwrap().len(), bars);
    }
}

#[tokio::test]
async fn a_trend_history_answers_its_points_and_its_disclaimer_to_pro_alone() {
    let bitcoin = bitcoin();
    let id = bitcoin.id.to_string();
    let catalog = FakeInstruments::default().and_delisted([bitcoin.clone()]);
    let fixture = Fixture::with(catalog);
    rank(&fixture, std::slice::from_ref(&bitcoin), &[]).await;

    for (range, interval, start) in [
        ("week", "1h", "2026-12-21T17:00:00.000Z"),
        ("month", "1h", "2026-12-21T17:00:00.000Z"),
        ("year", "1d", "2026-12-21T05:00:00.000Z"),
    ] {
        let query = format!("?range={range}");
        let history = fixture.trend_history(PRO_TOKEN, &id, &query).await;
        assert_eq!(
            history.json()["data"],
            json!({
                "interval": interval,
                "points": [{ "startsAt": start, "rank": 1, "score": 50 }],
                "disclaimer": "INFORMATIONAL_ONLY",
            })
        );
        let unknown = fixture.trend_history(PRO_TOKEN, UNKNOWN_ID, &query).await;
        assert_error(&unknown, 404, "INSTRUMENT_NOT_FOUND");
        for id in [id.as_str(), UNKNOWN_ID] {
            let refused = fixture.trend_history(TOKEN, id, &query).await;
            assert_error(&refused, 403, "PLAN_REQUIRED");
        }
    }
    for (query, message) in [("", "is required"), ("?range=day", IS_NOT_ACCEPTED)] {
        let refused = fixture.trend_history(PRO_TOKEN, &id, query).await;
        assert_fields(&refused, &json!({ "range": [message] }));
    }
}

/// Ranks the instruments in the order given, each at 50, for `reasons`, at `NOW`.
async fn rank(fixture: &Fixture, instruments: &[Instrument], reasons: &[TrendReason]) {
    let items = instruments.iter().zip(1..);
    let items = items.map(|(one, rank)| RankedInstrument {
        instrument: one.id,
        symbol: one.symbol.clone(),
        rank,
        score: 50,
        reasons: reasons.to_vec(),
    });
    let ranking = TrendRanking {
        computed_at: NOW,
        items: items.collect(),
    };
    fixture.markets.replace(&ranking).await.unwrap();
}

#[tokio::test]
async fn a_trend_answers_its_listing_its_place_and_its_reasons_in_the_list_and_on_the_page() {
    let bitcoin = bitcoin();
    let fixture = Fixture::with(FakeInstruments::with([bitcoin.clone()]));
    let quote = sample_quote(bitcoin.id, 88_250, NOW);
    fixture.markets.quotes.save(&[quote]).await.unwrap();
    let hour = InstrumentBar {
        instrument: bitcoin.id,
        bar: sample_bar(BarInterval::Hour, NOW),
    };
    fixture.markets.bars.save(&[hour]).await.unwrap();
    rank(&fixture, std::slice::from_ref(&bitcoin), &TrendReason::ALL).await;

    let list = fixture.get(TRENDS).await.json();
    let page = format!("/api/v1/markets/{}", bitcoin.id);
    let page = fixture.get(&page).await.json();

    let reasons = ["PRICE_UP", "PRICE_DOWN", "VOLUME_SURGE", "IN_THE_NEWS"];
    assert_eq!(
        list["data"],
        json!({
            "items": [{
                "instrument": instrument_of(&bitcoin),
                "quote": quote_of("88250"),
                "sparkline": ["18"],
                "rank": 1,
                "score": 50,
                "reasons": reasons,
            }],
            "more": false,
            "computedAt": "2026-12-21T17:00:00.000Z",
            "disclaimer": "INFORMATIONAL_ONLY",
            "sources": [{
                "source": "Bitstamp",
                "text": "Market data by Bitstamp",
                "link": "https://www.bitstamp.net",
            }],
        })
    );
    assert_eq!(
        page["data"]["trend"],
        json!({
            "rank": 1,
            "score": 50,
            "reasons": reasons,
            "computedAt": "2026-12-21T17:00:00.000Z",
        })
    );
}

#[tokio::test]
async fn without_a_ranking_the_trends_are_empty_with_their_disclaimer_and_no_time() {
    let fixture = Fixture::with(FakeInstruments::with([bitcoin()]));

    let list = fixture.get(TRENDS).await.json();

    assert_eq!(
        list["data"],
        json!({
            "items": [],
            "more": false,
            "computedAt": null,
            "disclaimer": "INFORMATIONAL_ONLY",
            "sources": [],
        })
    );
}

#[tokio::test]
async fn lite_sees_the_8_first_trends_and_pro_50_each_told_whether_others_follow() {
    let coin = |index| sample(&format!("C{index}"), "Coin", InstrumentClass::Crypto);
    let coins: Vec<Instrument> = (0..51).map(coin).collect();
    let fixture = Fixture::with(FakeInstruments::with(coins.clone()));

    for (ranked, token, seen, more) in [
        (8, TOKEN, 8, false),
        (9, TOKEN, 8, true),
        (9, PRO_TOKEN, 9, false),
        (50, PRO_TOKEN, 50, false),
        (51, PRO_TOKEN, 50, true),
    ] {
        rank(&fixture, &coins[..ranked], &[]).await;

        let list = fixture.send("GET", token, TRENDS).await.json();

        let items = list["data"]["items"].as_array().unwrap();
        let ranks: Vec<_> = items
            .iter()
            .filter_map(|one| one["rank"].as_u64())
            .collect();
        assert_eq!(ranks, (1..=seen).collect::<Vec<_>>(), "{ranked}");
        assert_eq!(list["data"]["more"], more, "{ranked}");
    }
}

#[tokio::test]
async fn an_instrument_ranked_ninth_shows_its_trend_on_its_page_to_pro_alone() {
    let coin = |index| sample(&format!("C{index}"), "Coin", InstrumentClass::Crypto);
    let coins: Vec<Instrument> = (0..9).map(coin).collect();
    let fixture = Fixture::with(FakeInstruments::with(coins.clone()));
    rank(&fixture, &coins, &[]).await;

    for (place, token, seen) in [
        (8, TOKEN, json!(8)),
        (9, TOKEN, json!(null)),
        (9, PRO_TOKEN, json!(9)),
    ] {
        let page = format!("/api/v1/markets/{}", coins[place - 1].id);
        let page = fixture.send("GET", token, &page).await.json();
        assert_eq!(page["data"]["trend"]["rank"], seen, "{place}");
    }
}
