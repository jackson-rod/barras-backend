//! The headlines of `barras-api` (BAR-37 plan, task 6), in-process through `TestClient`, on the app
//! `build_app` wires with news' and markets' ports as the binary wires them: each test with a
//! Postgres container of its own, every migration applied, and headlines kept by the repository
//! `barras-ingest` keeps them with. The test on the offline app needs no container.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_http::testing::{TestClient, TestRequest, TestResponse};
use barras_adapter_postgres::{DatabaseUrl, HeadlineRepository, Pools, migrate};
use barras_api::{Dependencies, MarketsPorts, NewsPorts, build_app};
use barras_kernel::{
    Entitlements, FixedTokens, InstrumentId, Plan, Principal, Role, SessionId, SystemClock, UserId,
};
use barras_news::domain::headline::TaggedHeadline;
use barras_news::ports::HeadlineStore as _;
use barras_news::testing::headline;
use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};

const LITE: &str = "token-of-a-person-on-lite";
const PRO: &str = "token-of-a-person-on-pro";
const EXPIRED: &str = "token-that-expired";

/// Bitcoin's id and Ether's, as the migration that lists Bitstamp's cryptos gives them.
const BITCOIN: &str = "01a295e5-e000-7000-8000-0000000a0001";
const ETHER: &str = "01a295e5-e000-7000-8000-0000000a0003";

/// When the newest headline of a test was published.
const NEWEST: OffsetDateTime = datetime!(2026-12-23 14:05 UTC);

/// The app whose verifier knows the three tokens, with `dependencies` for the rest.
fn app(dependencies: Dependencies) -> TestClient {
    let now = OffsetDateTime::now_utc();
    let on_lite = Principal {
        user_id: UserId::generate(),
        session_id: SessionId::generate(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at: now + Duration::minutes(15),
        signed_in_at: Some(now),
    };
    let on_pro = Principal {
        entitlements: Entitlements::new(Plan::Pro, None),
        ..on_lite
    };
    let expired = Principal {
        expires_at: now - Duration::SECOND,
        ..on_lite
    };
    let tokens = FixedTokens::new()
        .with(LITE, on_lite)
        .with(PRO, on_pro)
        .with(EXPIRED, expired);
    let dependencies = Dependencies {
        verifier: Arc::new(tokens),
        ..dependencies
    };
    TestClient::new(build_app(dependencies).unwrap().http())
}

/// The app on a container of the test's own, which holds `kept`.
struct News {
    client: TestClient,
    _postgres: PostgresContainer,
}

impl News {
    async fn with(kept: &[TaggedHeadline]) -> Self {
        let postgres = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(postgres.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        let stored = HeadlineRepository::new(&pools).record(kept, NEWEST).await;
        assert_eq!(stored.unwrap(), kept.len() as u64);
        let news = NewsPorts::wire(&pools, Arc::new(SystemClock));
        let client = app(Dependencies {
            markets: MarketsPorts::wire(&pools, Arc::new(SystemClock), &news),
            news,
            ..Dependencies::offline().unwrap()
        });
        Self {
            client,
            _postgres: postgres,
        }
    }
}

/// The headline published as many minutes before the newest, tagged with the instruments.
fn published(minutes: u32, instruments: &[&str]) -> TaggedHeadline {
    let ids = instruments.iter().map(|id| InstrumentId::parse(id));
    TaggedHeadline {
        headline: headline(
            &format!("Titular inventado {minutes}"),
            &format!("economia/{minutes}/"),
            NEWEST - Duration::MINUTE * minutes,
        ),
        instruments: ids.map(Result::unwrap).collect(),
    }
}

/// So many headlines, a minute apart; every tenth names Bitcoin.
fn many(count: u32) -> Vec<TaggedHeadline> {
    let one = |minutes: u32| match minutes.is_multiple_of(10) {
        true => published(minutes, &[BITCOIN]),
        false => published(minutes, &[]),
    };
    (0..count).map(one).collect()
}

async fn get(client: &TestClient, token: &str, path: &str) -> TestResponse {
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

fn titles(items: &Value) -> Vec<&str> {
    let items = items.as_array().unwrap().iter();
    items.map(|item| item["title"].as_str().unwrap()).collect()
}

fn el_espectador() -> Value {
    json!({
        "source": "El Espectador",
        "text": "Fuente: El Espectador",
        "link": "https://www.elespectador.com/",
    })
}

#[tokio::test]
async fn lite_reads_the_8_newest_and_is_refused_a_cursor() {
    let news = News::with(&many(9)).await;

    let page = data(&get(&news.client, LITE, "/news").await);
    let last = page["items"][7]["id"].as_str().unwrap();
    let further = get(&news.client, LITE, &format!("/news?cursor={last}")).await;

    let expected: Vec<_> = (0..8).map(|n| format!("Titular inventado {n}")).collect();
    assert_eq!(titles(&page["items"]), expected);
    assert_eq!(
        (&page["more"], &page["nextCursor"]),
        (&json!(true), &Value::Null)
    );
    assert_eq!(page["sources"], json!([el_espectador()]));
    let first = &page["items"][0];
    assert_eq!(
        *first,
        json!({
            "id": first["id"],
            "title": "Titular inventado 0",
            "link": "https://www.elespectador.com/economia/0/",
            "publishedAt": "2026-12-23T14:05:00.000Z",
            "section": "economia",
            "source": "El Espectador",
            "instrumentIds": [BITCOIN],
        })
    );
    assert_error(&further, 403, "PLAN_REQUIRED");
}

#[tokio::test]
async fn pro_follows_the_cursor_through_every_headline_once() {
    let news = News::with(&many(101)).await;

    let (mut sizes, mut ids) = (Vec::new(), BTreeSet::new());
    let mut path = "/news".to_owned();
    loop {
        let page = data(&get(&news.client, PRO, &path).await);
        let items = page["items"].as_array().unwrap();
        sizes.push(items.len());
        ids.extend(items.iter().map(|item| item["id"].to_string()));
        assert_eq!(page["more"], page["nextCursor"].is_string());
        match page["nextCursor"].as_str() {
            Some(next) => path = format!("/news?cursor={next}"),
            None => break,
        }
    }

    assert_eq!(sizes, [50, 50, 1]);
    assert_eq!(ids.len(), 101);
}

#[tokio::test]
async fn the_filter_keeps_an_instruments_headlines_and_one_of_none_an_empty_list() {
    let news = News::with(&many(21)).await;
    let of = async |id: &str| {
        let path = format!("/news?instrumentId={id}");
        data(&get(&news.client, LITE, &path).await)
    };

    let bitcoin = of(BITCOIN).await;
    let unknown = of(&InstrumentId::generate().to_string()).await;

    assert_eq!(
        titles(&bitcoin["items"]),
        [
            "Titular inventado 0",
            "Titular inventado 10",
            "Titular inventado 20"
        ]
    );
    assert_eq!(bitcoin["more"], false);
    assert_eq!(
        unknown,
        json!({ "items": [], "nextCursor": null, "more": false, "sources": [] })
    );
}

#[tokio::test]
async fn an_instruments_page_shows_its_3_newest_headlines_and_credits_them() {
    let kept = [
        published(4, &[BITCOIN]),
        published(1, &[BITCOIN, ETHER]),
        published(3, &[BITCOIN]),
        published(2, &[BITCOIN]),
        published(0, &[]),
    ];
    let news = News::with(&kept).await;
    let page = async |id: &str| data(&get(&news.client, LITE, &format!("/markets/{id}")).await);

    let bitcoin = page(BITCOIN).await;
    // Tether, which no headline names.
    let tether = page("01a295e5-e000-7000-8000-0000000a0002").await;

    assert_eq!(
        titles(&bitcoin["headlines"]),
        [
            "Titular inventado 1",
            "Titular inventado 2",
            "Titular inventado 3"
        ]
    );
    assert_eq!(
        bitcoin["headlines"][0],
        json!({
            "title": "Titular inventado 1",
            "link": "https://www.elespectador.com/economia/1/",
            "publishedAt": "2026-12-23T14:04:00.000Z",
            "section": "economia",
            "source": "El Espectador",
        })
    );
    let credited = |page: &Value| -> Vec<String> {
        let sources = page["sources"].as_array().unwrap().iter();
        sources.map(|owed| owed["source"].to_string()).collect()
    };
    assert_eq!(credited(&bitcoin), [r#""Bitstamp""#, r#""El Espectador""#]);
    assert_eq!(tether["headlines"], json!([]));
    assert_eq!(credited(&tether), [r#""Bitstamp""#]);
}

// Every request but the last is answered before the store, so none needs a container. No role lacks
// `news:read`, so none is answered `PERMISSION_DENIED`: the bearer guard's own tests hold it.
#[tokio::test]
async fn each_refusal_answers_its_code_and_the_offline_app_news_unavailable() {
    let client = app(Dependencies::offline().unwrap());
    let id = InstrumentId::generate();

    let anonymous = client.send(TestRequest::new("GET", "/api/v1/news")).await;
    let expired = get(&client, EXPIRED, "/news").await;
    let malformed = get(&client, PRO, "/news?instrumentId=BTC-USD&cursor=2").await;
    let cursor = get(&client, LITE, &format!("/news?cursor={id}")).await;
    let down = get(&client, LITE, "/news").await;

    assert_error(&anonymous, 401, "UNAUTHENTICATED");
    assert_error(&expired, 401, "TOKEN_EXPIRED");
    assert_error(&malformed, 422, "VALIDATION_FAILED");
    let invalid = json!(["is not valid"]);
    assert_eq!(
        malformed.json()["error"]["fields"],
        json!({ "instrumentId": invalid, "cursor": invalid })
    );
    assert_error(&cursor, 403, "PLAN_REQUIRED");
    assert_error(&down, 503, "NEWS_UNAVAILABLE");
}
