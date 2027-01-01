//! The routes of the catalog of instruments of `barras-api` (BAR-33 plan, task 5) and of Mercados
//! (BAR-36 plan, tasks 1 and 2), and of the trends (BAR-38 plan, task 5), in-process
//! through `TestClient`, on the app `build_app` wires with markets' ports as the binary wires them:
//! each test with a Postgres container of its own, every migration applied, so the catalog holds
//! what the migrations list. A token the test's verifier knows signs in; the catalog asks nothing
//! of identity. The tests on the offline app need no container.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_http::testing::{TestClient, TestRequest, TestResponse};
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_api::{Dependencies, MarketsPorts, NewsPorts, build_app};
use barras_kernel::{
    Entitlements, FixedTokens, Plan, Principal, Role, SessionId, SystemClock, UserId,
};
use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

const TOKEN: &str = "token-of-the-test";

/// The tokens of a person on Pro, and of one whose token has expired.
const PRO_TOKEN: &str = "token-of-a-person-on-pro";
const EXPIRED_TOKEN: &str = "token-that-expired";

/// Bitcoin's id, as the migration that lists Bitstamp's cryptos gives it.
const BITCOIN: &str = "01a295e5-e000-7000-8000-0000000a0001";

/// The instruments the migrations list: 40 cryptos and the 22 shares of the COLCAP.
const LISTED: usize = 62;

const IS_NOT_VALID: &str = "is not valid";
const IS_NOT_ACCEPTED: &str = "is not one of the accepted values";

/// The app whose verifier knows `TOKEN`, of a person on Lite, with `dependencies` for the rest.
fn app(dependencies: Dependencies) -> TestClient {
    let now = OffsetDateTime::now_utc();
    let principal = Principal {
        user_id: UserId::generate(),
        session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000001").unwrap(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at: now + Duration::minutes(15),
        signed_in_at: Some(now),
    };
    let on_pro = Principal {
        entitlements: Entitlements::new(Plan::Pro, None),
        ..principal
    };
    let expired = Principal {
        expires_at: now - Duration::SECOND,
        ..principal
    };
    let tokens = FixedTokens::new()
        .with(TOKEN, principal)
        .with(PRO_TOKEN, on_pro)
        .with(EXPIRED_TOKEN, expired);
    let dependencies = Dependencies {
        verifier: Arc::new(tokens),
        ..dependencies
    };
    TestClient::new(build_app(dependencies).unwrap().http())
}

/// The app with the catalog on a container of the test's own.
struct Catalog {
    client: TestClient,
    postgres: PostgresContainer,
}

impl Catalog {
    async fn start() -> Self {
        let postgres = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(postgres.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        let news = NewsPorts::wire(&pools, Arc::new(SystemClock));
        let client = app(Dependencies {
            markets: MarketsPorts::wire(&pools, Arc::new(SystemClock), &news),
            ..Dependencies::offline().unwrap()
        });
        Self { client, postgres }
    }

    /// The ids of the listed instruments in the order the database gives them by name.
    fn ids_by_name(&self) -> Vec<String> {
        let ids = self
            .postgres
            .psql("SELECT id FROM barras.instruments WHERE delisted_at IS NULL ORDER BY name, id");
        ids.lines().map(str::to_owned).collect()
    }
}

/// Writes a quote of Bitcoin given an hour ago and its closes of the last 26 hours, 1 to 26.
fn price_bitcoin(postgres: &PostgresContainer) {
    postgres.psql(&format!(
        "INSERT INTO barras.quotes_latest \
         VALUES ('{BITCOIN}', 88250.5, -1.25, 89900, 87010.25, 1204.55, 106301244.12, \
                 now() - interval '1 hour')"
    ));
    postgres.psql(&format!(
        "INSERT INTO barras.market_bars \
         SELECT '{BITCOIN}', '1h', date_trunc('hour', now()) - (26 - n) * interval '1 hour', \
                n, n, n, n, 1 \
         FROM generate_series(1, 26) AS n"
    ));
}

async fn get(client: &TestClient, path: &str) -> TestResponse {
    get_as(client, TOKEN, path).await
}

async fn get_as(client: &TestClient, token: &str, path: &str) -> TestResponse {
    let request = TestRequest::new("GET", &format!("/api/v1{path}"))
        .header("authorization", &format!("Bearer {token}"));
    client.send(request).await
}

/// The data of a 200.
fn data(response: &TestResponse) -> Value {
    assert_eq!(response.status, 200, "{}", response.json());
    response.json()["data"].clone()
}

fn assert_error(response: &TestResponse, status: u16, code: &str) {
    assert_eq!(response.status, status, "{}", response.json());
    assert_eq!(response.error_code().as_deref(), Some(code));
}

fn field_of(items: &Value, field: &str) -> Vec<String> {
    let items = items.as_array().unwrap();
    let field = |item: &Value| item[field].as_str().unwrap().to_owned();
    items.iter().map(field).collect()
}

#[tokio::test]
async fn the_pages_of_twenty_followed_through_next_give_every_instrument_once_by_name() {
    let catalog = Catalog::start().await;

    let mut ids = Vec::new();
    let mut sizes = Vec::new();
    let mut path = "/instruments".to_owned();
    loop {
        let page = data(&get(&catalog.client, &path).await);
        let items = field_of(&page["items"], "id");
        sizes.push(items.len());
        ids.extend(items);
        match page["next"].as_str() {
            Some(next) => path = format!("/instruments?after={next}"),
            None => break,
        }
    }

    assert_eq!(sizes, [20, 20, 20, 2]);
    assert_eq!(ids.len(), LISTED);
    assert_eq!(ids, catalog.ids_by_name());
}

#[tokio::test]
async fn the_class_and_the_text_keep_their_instruments() {
    let catalog = Catalog::start().await;

    let stocks = data(&get(&catalog.client, "/instruments?class=stocks&limit=50").await);
    let bitcoin = data(&get(&catalog.client, "/instruments?q=bitcoin").await);

    assert_eq!(stocks["items"].as_array().unwrap().len(), 22);
    assert_eq!(stocks["next"], Value::Null);
    assert!(
        field_of(&stocks["items"], "class")
            .iter()
            .all(|class| class == "stocks")
    );
    assert_eq!(
        field_of(&bitcoin["items"], "symbol"),
        ["BTC-USD", "BCH-USD"]
    );
    assert_eq!(bitcoin["next"], Value::Null);
}

#[tokio::test]
async fn an_instrument_is_read_by_its_id_and_an_unknown_id_is_not_found() {
    let catalog = Catalog::start().await;

    let bitcoin = data(&get(&catalog.client, &format!("/instruments/{BITCOIN}")).await);
    let unknown = get(
        &catalog.client,
        &format!("/instruments/{}", UserId::generate()),
    )
    .await;

    assert_eq!(
        bitcoin,
        json!({
            "id": BITCOIN,
            "symbol": "BTC-USD",
            "name": "Bitcoin",
            "class": "crypto",
            "currency": "USD",
            "onboardingCode": "btc",
        })
    );
    assert_error(&unknown, 404, "INSTRUMENT_NOT_FOUND");
}

#[tokio::test]
async fn a_query_that_breaks_every_rule_names_each_parameter() {
    let catalog = Catalog::start().await;
    let after = BITCOIN.to_uppercase();

    let response = get(
        &catalog.client,
        &format!("/instruments?limit=51&after={after}&class=bonds&q=%20%20"),
    )
    .await;

    assert_error(&response, 422, "VALIDATION_FAILED");
    assert_eq!(
        response.json()["error"]["fields"],
        json!({
            "after": [IS_NOT_VALID],
            "class": [IS_NOT_ACCEPTED],
            "limit": [IS_NOT_VALID],
            "q": [IS_NOT_VALID],
        })
    );
}

// A path's id is read as a canonical UUID before the handler runs (BAR-23 plan S6), so a symbol or
// an id in upper case names no route, and never reaches the offline store, which would answer
// unavailable.
#[tokio::test]
async fn an_instrument_path_without_a_canonical_uuid_answers_route_not_found() {
    let client = app(Dependencies::offline().unwrap());

    for id in ["BTC-USD".to_owned(), BITCOIN.to_uppercase()] {
        let response = get(&client, &format!("/instruments/{id}")).await;

        assert_error(&response, 404, "ROUTE_NOT_FOUND");
    }
}

// Every request is one the store would take, so each reaches the offline store, which answers
// unavailable, as Postgres down would (BAR-33 plan S5).
#[tokio::test]
async fn each_route_answers_markets_unavailable_on_the_offline_app() {
    let client = app(Dependencies::offline().unwrap());

    for path in [
        "/instruments".to_owned(),
        format!("/instruments/{BITCOIN}"),
        "/markets".to_owned(),
        "/markets/popular".to_owned(),
        format!("/markets/{BITCOIN}"),
        format!("/markets/{BITCOIN}/bars?range=day"),
        format!("/markets/{BITCOIN}/bars?range=month"),
        "/trends".to_owned(),
    ] {
        let response = get(&client, &path).await;

        assert_error(&response, 503, "MARKETS_UNAVAILABLE");
    }
    for path in ["bars?range=all", "trend-history?range=year"] {
        let path = format!("/markets/{BITCOIN}/{path}");
        let response = get_as(&client, PRO_TOKEN, &path).await;

        assert_error(&response, 503, "MARKETS_UNAVAILABLE");
    }
}

#[tokio::test]
async fn mercados_lists_every_instrument_in_pages_of_50_with_its_prices() {
    let catalog = Catalog::start().await;
    price_bitcoin(&catalog.postgres);

    let first = data(&get(&catalog.client, "/markets").await);
    let next = first["next"].as_str().unwrap();
    let last = data(&get(&catalog.client, &format!("/markets?after={next}")).await);
    let bitcoin = data(&get(&catalog.client, "/markets?class=crypto&q=btc").await);

    let mut ids = Vec::new();
    for page in [&first, &last] {
        let items = page["items"].as_array().unwrap();
        ids.extend(
            items
                .iter()
                .map(|item| item["instrument"]["id"].as_str().unwrap()),
        );
    }
    assert_eq!(first["items"].as_array().unwrap().len(), 50);
    assert_eq!(ids, catalog.ids_by_name());
    assert_eq!(last["next"], Value::Null);
    let item = &bitcoin["items"][0];
    assert_eq!(item["instrument"]["id"], BITCOIN);
    assert_eq!(item["instrument"]["onboardingCode"], "btc");
    assert_eq!(item["quote"]["price"], "88250.5");
    assert_eq!(item["quote"]["change24h"], "-1.25");
    let closes: Vec<String> = (3..=26).map(|close| close.to_string()).collect();
    assert_eq!(item["sparkline"], json!(closes));
    let unpriced = first["items"].as_array().unwrap().iter();
    let unpriced = unpriced.filter(|item| item["quote"].is_null());
    assert!(unpriced.count() > 0);
}

#[tokio::test]
async fn the_popular_hold_the_quoted_cryptos_and_a_page_its_attribution_delisted_or_not() {
    let catalog = Catalog::start().await;
    price_bitcoin(&catalog.postgres);

    let popular = data(&get(&catalog.client, "/markets/popular").await);
    let listed = data(&get(&catalog.client, &format!("/markets/{BITCOIN}")).await);
    catalog.postgres.psql(&format!(
        "UPDATE barras.instruments SET delisted_at = listed_at + interval '1 day' \
         WHERE id = '{BITCOIN}'"
    ));
    let delisted = data(&get(&catalog.client, &format!("/markets/{BITCOIN}")).await);
    let none_popular = data(&get(&catalog.client, "/markets/popular").await);
    let unknown = get(&catalog.client, &format!("/markets/{}", UserId::generate())).await;

    assert_eq!(popular["items"].as_array().unwrap().len(), 1);
    assert_eq!(popular["items"][0]["instrument"]["id"], BITCOIN);
    assert_eq!(popular["items"][0]["instrument"]["onboardingCode"], "btc");
    assert_eq!(listed["instrument"]["onboardingCode"], "btc");
    assert_eq!(listed["delistedAt"], Value::Null);
    assert_eq!(
        listed["sources"],
        json!([{
            "source": "Bitstamp",
            "text": "Market data by Bitstamp",
            "link": "https://www.bitstamp.net",
        }])
    );
    assert!(delisted["delistedAt"].is_string());
    assert_eq!(delisted["quote"], listed["quote"]);
    assert_eq!(none_popular["items"], json!([]));
    assert_error(&unknown, 404, "INSTRUMENT_NOT_FOUND");
}

#[tokio::test]
async fn mercados_refuses_a_query_that_breaks_its_rules_and_a_request_without_a_token() {
    let client = app(Dependencies::offline().unwrap());

    let refused = get(&client, "/markets?limit=51&class=bonds").await;

    assert_error(&refused, 422, "VALIDATION_FAILED");
    assert_eq!(
        refused.json()["error"]["fields"],
        json!({ "class": [IS_NOT_ACCEPTED], "limit": [IS_NOT_VALID] })
    );
    let page = format!("/markets/{BITCOIN}");
    let bars = format!("{page}/bars?range=day");
    let history = format!("{page}/trend-history?range=week");
    for path in [
        "/markets",
        "/markets/popular",
        "/trends",
        &page,
        &bars,
        &history,
    ] {
        let request = TestRequest::new("GET", &format!("/api/v1{path}"));

        assert_error(&client.send(request).await, 401, "UNAUTHENTICATED");
        assert_error(
            &get_as(&client, EXPIRED_TOKEN, path).await,
            401,
            "TOKEN_EXPIRED",
        );
    }
}

#[tokio::test]
async fn a_chart_is_read_by_range_with_the_year_and_everything_for_pro_alone() {
    let catalog = Catalog::start().await;
    price_bitcoin(&catalog.postgres);
    let bars = |range: &str| format!("/markets/{BITCOIN}/bars{range}");
    let client = &catalog.client;

    let week = data(&get(client, &bars("?range=week")).await);
    let day = data(&get(client, &bars("?range=day")).await);
    let unranged = get(client, &bars("")).await;
    let unknown = format!("/markets/{}/bars", UserId::generate());
    let not_found = get(client, &format!("{unknown}?range=day")).await;
    let refused_first = get(client, &format!("{unknown}?range=year")).await;

    assert_eq!(
        (&week["currency"], &week["interval"]),
        (&json!("USD"), &json!("1h"))
    );
    let closes: Vec<String> = (1..=26).map(|close| close.to_string()).collect();
    assert_eq!(field_of(&week["bars"], "close"), closes);
    assert_eq!((&day["interval"], &day["bars"]), (&json!("1m"), &json!([])));
    assert_error(&unranged, 422, "VALIDATION_FAILED");
    assert_error(&not_found, 404, "INSTRUMENT_NOT_FOUND");
    assert_error(&refused_first, 403, "PLAN_REQUIRED");
    let month = data(&get(client, &bars("?range=month")).await);
    assert_eq!(month, week);
    for (range, interval) in [("?range=year", "1d"), ("?range=all", "1d")] {
        assert_error(&get(client, &bars(range)).await, 403, "PLAN_REQUIRED");
        let seen = data(&get_as(client, PRO_TOKEN, &bars(range)).await);
        assert_eq!(seen["interval"], interval);
    }
}

#[tokio::test]
async fn pro_reads_the_hours_of_2_years_ago_and_everything_by_days_until_the_1001st() {
    let catalog = Catalog::start().await;
    let client = &catalog.client;
    // The days of Bogotá, read back from the database's own clock, as the app reads the system's.
    let day = |ago: u32| {
        catalog.postgres.psql(&format!(
            "SELECT ((now() AT TIME ZONE 'America/Bogota')::date - {ago})::text"
        ))
    };
    let store = |interval: &str, step: &str, ago: u32, bars: u32| {
        catalog.postgres.psql(&format!(
            "INSERT INTO barras.market_bars \
             SELECT '{BITCOIN}', '{interval}', \
                    date_trunc('day', now(), 'America/Bogota') - {ago} * interval '1 day' \
                    + n * interval '1 {step}', n + 1, n + 1, n + 1, n + 1, 1 \
             FROM generate_series(0, {bars} - 1) AS n"
        ));
    };
    store("1h", "hour", 730, 3);
    store("1d", "day", 999, 1_000);
    let chart = |query: &str| format!("/markets/{BITCOIN}/bars?range={query}");

    // The month that ends 700 days ago begins 730 days ago.
    let of_2_years_ago = chart(&format!("month&before={}", day(700)));
    let old = data(&get_as(client, PRO_TOKEN, &of_2_years_ago).await);
    assert_eq!(field_of(&old["bars"], "close"), ["1", "2", "3"]);
    assert_eq!(old["interval"], "1h");
    assert_error(&get(client, &of_2_years_ago).await, 403, "PLAN_REQUIRED");
    let older = chart(&format!("month&before={}", day(732)));
    let refused = get_as(client, PRO_TOKEN, &older).await;
    assert_error(&refused, 422, "VALIDATION_FAILED");
    assert_eq!(
        refused.json()["error"]["fields"],
        json!({ "before": [IS_NOT_VALID] })
    );

    let daily = data(&get_as(client, PRO_TOKEN, &chart("all")).await);
    assert_eq!(daily["interval"], "1d");
    assert_eq!(daily["bars"].as_array().unwrap().len(), 1_000);
    store("1d", "day", 1_000, 1);
    let weekly = data(&get_as(client, PRO_TOKEN, &chart("all")).await);
    assert_eq!(weekly["interval"], "1w");
    // 1,001 days touch 143 weeks, or 144 when neither end is whole.
    let weeks = weekly["bars"].as_array().unwrap().len();
    assert!((143..=144).contains(&weeks), "{weeks}");
    assert_error(&get(client, &chart("all")).await, 403, "PLAN_REQUIRED");
}

#[tokio::test]
async fn an_instruments_trend_history_is_pro_s_by_hours_and_by_days() {
    let catalog = Catalog::start().await;
    let client = &catalog.client;
    catalog.postgres.psql(&format!(
        "INSERT INTO barras.trend_history (instrument_id, hour, score, rank) \
         SELECT '{BITCOIN}', date_trunc('day', now(), 'America/Bogota') - interval '2 days' \
                + n * interval '1 hour', 50 + n, 9 - n \
         FROM generate_series(0, 5) AS n"
    ));
    let history = |range: &str| format!("/markets/{BITCOIN}/trend-history?range={range}");

    for (range, ranks) in [
        ("week", vec![9, 8, 7, 6, 5, 4]),
        ("month", vec![9, 8, 7, 6, 5, 4]),
        ("year", vec![4]),
    ] {
        let seen = data(&get_as(client, PRO_TOKEN, &history(range)).await);
        let points = seen["points"].as_array().unwrap();
        let of_points: Vec<_> = points.iter().map(|point| point["rank"].clone()).collect();
        assert_eq!(json!(of_points), json!(ranks), "{range}");
        assert_eq!(points[points.len() - 1]["score"], 55);
        assert_eq!(seen["disclaimer"], "INFORMATIONAL_ONLY");
        assert_error(&get(client, &history(range)).await, 403, "PLAN_REQUIRED");
    }
    let unknown = format!("/markets/{}/trend-history?range=week", UserId::generate());
    let unknown = get_as(client, PRO_TOKEN, &unknown).await;
    assert_error(&unknown, 404, "INSTRUMENT_NOT_FOUND");
}

/// Ranks 51 of the listed instruments, Bitcoin first, a minute ago, since a ranking 24 hours old
/// counts as none. Answers its time as the API writes it, the microseconds cut.
fn rank_51(postgres: &PostgresContainer) -> String {
    postgres.psql(&format!(
        "INSERT INTO barras.trends (instrument_id, rank, score, reasons, computed_at) \
         SELECT id, rank, 101 - rank, ARRAY['PRICE_UP', 'IN_THE_NEWS'], \
                date_trunc('second', now()) - interval '59.876544 seconds' \
         FROM (SELECT id, row_number() OVER (ORDER BY id <> '{BITCOIN}', symbol) AS rank \
               FROM barras.instruments WHERE delisted_at IS NULL) AS ranked \
         WHERE rank <= 51"
    ));
    postgres.psql(
        "SELECT to_char(computed_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.\"123Z\"') \
         FROM barras.trends WHERE rank = 1",
    )
}

fn ranks(trends: &Value) -> Vec<u64> {
    let items = trends["items"].as_array().unwrap().iter();
    items.map(|item| item["rank"].as_u64().unwrap()).collect()
}

#[tokio::test]
async fn the_trends_are_the_8_first_on_lite_and_50_on_pro_and_empty_before_any_ranking() {
    let catalog = Catalog::start().await;
    let client = &catalog.client;

    let empty = data(&get(client, "/trends").await);
    price_bitcoin(&catalog.postgres);
    let computed_at = rank_51(&catalog.postgres);
    let lite = data(&get(client, "/trends").await);
    let pro = data(&get_as(client, PRO_TOKEN, "/trends").await);
    catalog
        .postgres
        .psql("DELETE FROM barras.trends WHERE rank = 51");
    let every_one = data(&get_as(client, PRO_TOKEN, "/trends").await);
    let listing = data(&get(client, "/markets?class=crypto&q=btc").await)["items"][0].take();

    assert_eq!(
        empty,
        json!({
            "items": [],
            "more": false,
            "computedAt": null,
            "disclaimer": "INFORMATIONAL_ONLY",
            "sources": [],
        })
    );
    assert_eq!(ranks(&lite), (1..=8).collect::<Vec<_>>());
    assert_eq!(ranks(&pro), (1..=50).collect::<Vec<_>>());
    assert_eq!(every_one["items"], pro["items"]);
    assert_eq!(
        (&lite["more"], &pro["more"], &every_one["more"]),
        (&json!(true), &json!(true), &json!(false))
    );
    for list in [&lite, &pro] {
        assert_eq!(list["computedAt"], computed_at.as_str());
        assert_eq!(list["disclaimer"], "INFORMATIONAL_ONLY");
        assert_eq!(list["sources"][0]["source"], "Bitstamp");
    }
    // An item is one of Mercados', with its place.
    assert_eq!(listing["quote"]["price"], "88250.5");
    assert_eq!(
        lite["items"][0],
        json!({
            "instrument": listing["instrument"],
            "quote": listing["quote"],
            "sparkline": listing["sparkline"],
            "rank": 1,
            "score": 100,
            "reasons": ["PRICE_UP", "IN_THE_NEWS"],
        })
    );
}

#[tokio::test]
async fn an_instruments_page_has_its_trend_until_it_is_delisted_and_leaves_the_list() {
    let catalog = Catalog::start().await;
    let page = format!("/markets/{BITCOIN}");
    let unranked = data(&get(&catalog.client, &page).await);
    let computed_at = rank_51(&catalog.postgres);

    let ranked = data(&get(&catalog.client, &page).await);
    catalog.postgres.psql(&format!(
        "UPDATE barras.instruments SET delisted_at = listed_at + interval '1 day' \
         WHERE id = '{BITCOIN}'"
    ));
    let delisted = data(&get(&catalog.client, &page).await);
    let list = data(&get(&catalog.client, "/trends").await);

    assert_eq!(unranked["trend"], Value::Null);
    assert_eq!(
        ranked["trend"],
        json!({
            "rank": 1,
            "score": 100,
            "reasons": ["PRICE_UP", "IN_THE_NEWS"],
            "computedAt": computed_at,
        })
    );
    assert_eq!(delisted["trend"], Value::Null);
    assert_eq!(ranks(&list), (2..=9).collect::<Vec<_>>());
}
