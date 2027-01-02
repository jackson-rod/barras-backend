//! The routes of what a person on Pro follows, over the markets module's use cases on its fakes: the
//! lists of instruments and the price alerts (BAR-53 spec §3.10, §3.11). Each answers its shape, a
//! body that breaks a rule names every field at once, each code answers its status, whoever is not on
//! Pro is refused everywhere, and the largest answer of the lists stays under 64 KB compressed.

use std::sync::Arc;

use barras_kernel::{
    Entitlements, FixedClock, FixedTokens, Plan, Principal, Role, SessionId, UserId, uuid_at,
};
use barras_markets::application::{
    CreatePriceAlert, CreateWatchlist, DeletePriceAlert, DeleteWatchlist, EditPriceAlert,
    EditWatchlist, ListPriceAlerts, ListWatchlists,
};
use barras_markets::domain::bar::{Bar, InstrumentBar};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::instrument::Instrument;
use barras_markets::domain::instrument_class::InstrumentClass;
use barras_markets::domain::market_listing::SourceAttributions;
use barras_markets::domain::market_quote::MarketQuote;
use barras_markets::domain::price_alert::PriceAlertId;
use barras_markets::ports::{BarStore, QuoteStore};
use barras_markets::testing::{
    FAKE_SOURCE, FakeInstruments, FakeMarkets, FakePriceAlerts, FakeWatchlists, sample,
    sample_quote,
};
use serde_json::{Value, json};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};

use super::markets::{OWED, busy_figures, instrument_of, quote_of};
use super::support::{assert_error, fixture_metrics};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{HttpApp, TrackerUseCases, metadata_problems, tracker_routes};

const LITE: &str = "token-of-a-person-on-lite";
const PRO: &str = "token-of-a-person-on-pro";
const OTHER: &str = "token-of-another-on-pro";

const NOW: OffsetDateTime = datetime!(2026-12-21 17:00 UTC);

const LISTS: &str = "/api/v1/watchlists";
const ALERTS: &str = "/api/v1/price-alerts";

const IS_REQUIRED: &str = "is required";
const IS_NOT_VALID: &str = "is not valid";

/// An id made now, another each time.
fn new_id() -> String {
    uuid_at(NOW).to_string()
}

/// The routes over a catalog of Bitcoin, at 100 dollars, a stock and a delisted crypto.
struct Fixture {
    bitcoin: Instrument,
    stock: Instrument,
    gone: Instrument,
    watchlists: Arc<FakeWatchlists>,
    alerts: Arc<FakePriceAlerts>,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    async fn start() -> Self {
        let bitcoin = sample("BTC-USD", "Bitcoin", InstrumentClass::Crypto);
        let stock = sample("ECOPETROL", "Ecopetrol", InstrumentClass::Stocks);
        let gone = sample("DOGE-USD", "Dogecoin", InstrumentClass::Crypto);
        let catalog = FakeInstruments::with([bitcoin.clone(), stock.clone()]);
        let markets = Arc::new(FakeMarkets::of(catalog.and_delisted([gone.clone()])));
        let quote = sample_quote(bitcoin.id, 100, NOW);
        markets.quotes.save(&[quote]).await.unwrap();
        let (app, watchlists, alerts) = app_over(&markets);
        let client = TestClient::new(&app);
        Self {
            bitcoin,
            stock,
            gone,
            watchlists,
            alerts,
            app,
            client,
        }
    }

    async fn send(
        &self,
        method: &str,
        token: &str,
        path: &str,
        body: Option<&Value>,
    ) -> TestResponse {
        send(&self.client, method, token, path, body).await
    }

    async fn post(&self, path: &str, body: &Value) -> TestResponse {
        self.send("POST", PRO, path, Some(body)).await
    }

    async fn put(&self, path: &str, body: &Value) -> TestResponse {
        self.send("PUT", PRO, path, Some(body)).await
    }

    async fn get(&self, path: &str) -> Value {
        let response = self.send("GET", PRO, path, None).await;
        assert_eq!(response.status, 200, "{}", response.json());
        response.json()["data"].take()
    }

    /// The body of a list of these instruments.
    fn list(&self, name: &str, instruments: &[&Instrument]) -> Value {
        let ids: Vec<_> = instruments.iter().map(|one| one.id.to_string()).collect();
        json!({ "id": new_id(), "name": name, "instrumentIds": ids })
    }

    /// The body of an alert of Bitcoin.
    fn alert(&self, price: &str) -> Value {
        json!({ "id": new_id(), "instrumentId": self.bitcoin.id.to_string(), "price": price })
    }
}

fn app_over(markets: &Arc<FakeMarkets>) -> (HttpApp, Arc<FakeWatchlists>, Arc<FakePriceAlerts>) {
    let watchlists = Arc::new(FakeWatchlists::over(Arc::clone(markets)));
    let alerts = Arc::new(FakePriceAlerts::default());
    let clock = Arc::new(FixedClock::new(NOW));
    let use_cases = TrackerUseCases {
        list_watchlists: ListWatchlists {
            watchlists: watchlists.clone(),
            attributions: SourceAttributions(vec![(FAKE_SOURCE, OWED)]),
        },
        create_watchlist: CreateWatchlist {
            watchlists: watchlists.clone(),
            clock: clock.clone(),
        },
        edit_watchlist: EditWatchlist {
            watchlists: watchlists.clone(),
            clock: clock.clone(),
        },
        delete_watchlist: DeleteWatchlist {
            watchlists: watchlists.clone(),
            clock: clock.clone(),
        },
        list_price_alerts: ListPriceAlerts {
            alerts: alerts.clone(),
        },
        create_price_alert: CreatePriceAlert {
            alerts: alerts.clone(),
            markets: markets.clone(),
            clock: clock.clone(),
        },
        edit_price_alert: EditPriceAlert {
            alerts: alerts.clone(),
            markets: markets.clone(),
            clock: clock.clone(),
        },
        delete_price_alert: DeletePriceAlert {
            alerts: alerts.clone(),
            clock: clock.clone(),
        },
    };
    let on = |entitlements| Principal {
        user_id: UserId::generate(),
        session_id: SessionId::generate(),
        role: Role::Trader,
        entitlements,
        expires_at: NOW + Duration::minutes(15),
        signed_in_at: None,
    };
    let tokens = FixedTokens::new()
        .with(LITE, on(Entitlements::lite()))
        .with(PRO, on(Entitlements::new(Plan::Pro, None)))
        .with(OTHER, on(Entitlements::new(Plan::Pro, None)));
    let app = HttpApp::builder(fixture_metrics())
        .routes(tracker_routes(use_cases))
        .authentication(Arc::new(tokens), clock)
        .build()
        .unwrap();
    (app, watchlists, alerts)
}

async fn send(
    client: &TestClient,
    method: &str,
    token: &str,
    path: &str,
    body: Option<&Value>,
) -> TestResponse {
    let mut request =
        TestRequest::new(method, path).header("authorization", &format!("Bearer {token}"));
    if let Some(body) = body {
        request = request.json(body);
    }
    client.send(request).await
}

fn assert_fields(response: &TestResponse, fields: &Value) {
    assert_error(response, 422, "VALIDATION_FAILED");
    assert_eq!(&response.json()["error"]["fields"], fields);
}

/// Each route, with a body it takes.
fn routes(fixture: &Fixture) -> [(&'static str, String, Option<Value>); 8] {
    let (list, alert) = (fixture.list("Cripto", &[]), fixture.alert("120"));
    let change = json!({ "name": "Cripto", "instrumentIds": [] });
    let (one_list, one_alert) = (
        format!("{LISTS}/{}", new_id()),
        format!("{ALERTS}/{}", new_id()),
    );
    [
        ("GET", LISTS.to_owned(), None),
        ("POST", LISTS.to_owned(), Some(list)),
        ("PUT", one_list.clone(), Some(change)),
        ("DELETE", one_list, None),
        ("GET", ALERTS.to_owned(), None),
        ("POST", ALERTS.to_owned(), Some(alert)),
        ("PUT", one_alert.clone(), Some(json!({ "price": "120" }))),
        ("DELETE", one_alert, None),
    ]
}

#[tokio::test]
async fn without_pro_a_person_reads_and_deletes_alone_and_each_route_refuses_nobody_and_an_outage()
{
    let fixture = Fixture::start().await;
    for (method, path, body) in routes(&fixture) {
        let lite = fixture.send(method, LITE, &path, body.as_ref()).await;
        match (method, path.starts_with(LISTS)) {
            ("GET", _) => assert_eq!(lite.status, 200, "{path}"),
            ("DELETE", true) => assert_error(&lite, 404, "WATCHLIST_NOT_FOUND"),
            ("DELETE", false) => assert_error(&lite, 404, "ALERT_NOT_FOUND"),
            _ => assert_error(&lite, 403, "PLAN_REQUIRED"),
        }
        let nobody = fixture.send(method, "no-token", &path, body.as_ref()).await;
        assert_error(&nobody, 401, "UNAUTHENTICATED");
    }
    fixture.watchlists.outage.set(true);
    fixture.alerts.outage.set(true);
    for (method, path, body) in routes(&fixture) {
        let down = fixture.send(method, PRO, &path, body.as_ref()).await;
        assert_error(&down, 503, "MARKETS_UNAVAILABLE");
    }
}

#[tokio::test]
async fn the_lists_answer_their_order_each_instrument_once_and_whom_the_prices_are_owed_to() {
    let fixture = Fixture::start().await;
    let (bitcoin, gone) = (&fixture.bitcoin, &fixture.gone);
    let empty = json!({ "lists": [], "instruments": [], "sources": [] });
    assert_eq!(fixture.get(LISTS).await, empty);
    let first = fixture.list(" Cripto ", &[gone, bitcoin]);
    let second = fixture.list("Otra", &[bitcoin]);

    let made = fixture.post(LISTS, &first).await;
    assert_eq!(made.status, 201, "{}", made.json());
    let mut first = first;
    first["name"] = json!("Cripto");
    assert_eq!(made.json()["data"], first);
    assert_eq!(fixture.post(LISTS, &second).await.status, 201);

    let read = fixture.get(LISTS).await;
    assert_eq!(read["lists"], json!([first, second]));
    let instruments = read["instruments"].as_array().unwrap();
    assert_eq!(instruments.len(), 2);
    assert_eq!(
        instruments[0],
        json!({
            "instrument": instrument_of(bitcoin),
            "delistedAt": null,
            "quote": quote_of("100"),
            "sparkline": [],
        })
    );
    assert_eq!(instruments[1]["instrument"], instrument_of(gone));
    assert!(instruments[1]["delistedAt"].is_string());
    assert_eq!(
        read["sources"],
        json!([{ "source": OWED.source, "text": OWED.text, "link": OWED.link }])
    );
    let others = fixture.send("GET", OTHER, LISTS, None).await;
    assert_eq!(others.json()["data"], empty);
}

#[tokio::test]
async fn a_list_that_breaks_its_rules_names_each_field_at_once() {
    let fixture = Fixture::start().await;
    let path = format!("{LISTS}/{}", new_id());
    let missing = json!({ "name": [IS_REQUIRED], "instrumentIds": [IS_REQUIRED] });
    assert_fields(&fixture.put(&path, &json!({})).await, &missing);
    let mut missing = missing;
    missing["id"] = json!([IS_REQUIRED]);
    assert_fields(&fixture.post(LISTS, &json!({})).await, &missing);

    let id = fixture.bitcoin.id.to_string();
    // Refused whole, before any of its 51 is read.
    let many = vec!["none"; 51];
    let not_valid = json!([IS_NOT_VALID]);
    for (ids, fields) in [
        (json!(many), json!({ "instrumentIds": not_valid })),
        (json!([id, id]), json!({ "instrumentIds": not_valid })),
        (
            json!([id, "none", "1"]),
            json!({ "instrumentIds[1]": not_valid, "instrumentIds[2]": not_valid }),
        ),
    ] {
        let mut expected = fields;
        expected["name"] = not_valid.clone();
        let body = json!({ "name": " ", "instrumentIds": ids });
        assert_fields(&fixture.put(&path, &body).await, &expected);
        expected["id"] = not_valid.clone();
        let body = json!({ "id": "1", "name": "a".repeat(41), "instrumentIds": ids });
        assert_fields(&fixture.post(LISTS, &body).await, &expected);
    }
    let mut late = fixture.list("Cripto", &[]);
    late["id"] = json!(uuid_at(NOW - Duration::days(91)).to_string());
    let late = fixture.post(LISTS, &late).await;
    assert_fields(&late, &json!({ "id": not_valid }));
}

#[tokio::test]
async fn a_list_is_made_once_changed_whole_and_deleted_for_good() {
    let fixture = Fixture::start().await;
    let list = fixture.list("Cripto", &[&fixture.bitcoin]);
    let path = format!("{LISTS}/{}", list["id"].as_str().unwrap());
    assert_eq!(fixture.post(LISTS, &list).await.status, 201);

    let change = json!({ "name": "Todo", "instrumentIds": [fixture.stock.id.to_string()] });
    let changed = fixture.put(&path, &change).await;
    assert_eq!(changed.status, 200);
    let now = json!({
        "id": list["id"], "name": "Todo", "instrumentIds": [fixture.stock.id.to_string()],
    });
    assert_eq!(changed.json()["data"], now);
    let repeat = fixture.post(LISTS, &list).await;
    assert_eq!((repeat.status, &repeat.json()["data"]), (200, &now));
    let mut other = list.clone();
    other["name"] = json!("Otra");
    let taken = fixture.post(LISTS, &other).await;
    assert_error(&taken, 409, "RECORD_ID_TAKEN");
    let unknown = json!({ "name": "Todo", "instrumentIds": [new_id()] });
    let unknown = fixture.put(&path, &unknown).await;
    assert_error(&unknown, 404, "INSTRUMENT_NOT_FOUND");

    for (method, body) in [("PUT", Some(&change)), ("DELETE", None)] {
        let others = fixture.send(method, OTHER, &path, body).await;
        assert_error(&others, 404, "WATCHLIST_NOT_FOUND");
    }
    let deleted = fixture.send("DELETE", PRO, &path, None).await;
    assert_eq!(
        (deleted.status, &deleted.json()["data"]),
        (200, &Value::Null)
    );
    let late = fixture.post(LISTS, &list).await;
    assert_error(&late, 409, "RECORD_DELETED");

    for _ in 0..10 {
        let list = fixture.list("Cripto", &[]);
        assert_eq!(fixture.post(LISTS, &list).await.status, 201);
    }
    let past = fixture.post(LISTS, &fixture.list("Cripto", &[])).await;
    assert_error(&past, 409, "WATCHLIST_LIMIT_REACHED");
}

#[tokio::test]
async fn an_alert_answers_its_instrument_and_which_way_its_price_is_reached() {
    let fixture = Fixture::start().await;
    assert_eq!(fixture.get(ALERTS).await, json!({ "items": [] }));
    let (rise, fall) = (fixture.alert("120.50"), fixture.alert("80"));
    let of = |sent: &Value, price: &str, direction: &str| {
        json!({
            "id": sent["id"],
            "instrument": instrument_of(&fixture.bitcoin),
            "price": price,
            "direction": direction,
            "state": "waiting",
            "firedAt": null,
        })
    };
    let (mut rising, falling) = (of(&rise, "120.5", "above"), of(&fall, "80", "below"));

    for (sent, alert) in [(&rise, &rising), (&fall, &falling)] {
        let made = fixture.post(ALERTS, sent).await;
        assert_eq!((made.status, &made.json()["data"]), (201, alert));
    }
    let id = PriceAlertId::parse(rise["id"].as_str().unwrap()).unwrap();
    fixture.alerts.fire(id, NOW);
    rising["state"] = json!("fired");
    rising["firedAt"] = json!("2026-12-21T17:00:00.000Z");
    assert_eq!(
        fixture.get(ALERTS).await,
        json!({ "items": [falling, rising] })
    );
    let repeat = fixture.post(ALERTS, &rise).await;
    assert_eq!((repeat.status, &repeat.json()["data"]), (200, &rising));

    let path = format!("{ALERTS}/{id}");
    let on = fixture.put(&path, &json!({ "price": "90" })).await;
    assert_eq!(
        (on.status, &on.json()["data"]),
        (200, &of(&rise, "90", "below"))
    );
    for (method, body) in [("PUT", Some(json!({ "price": "90" }))), ("DELETE", None)] {
        let others = fixture.send(method, OTHER, &path, body.as_ref()).await;
        assert_error(&others, 404, "ALERT_NOT_FOUND");
    }
    let deleted = fixture.send("DELETE", PRO, &path, None).await;
    assert_eq!(
        (deleted.status, &deleted.json()["data"]),
        (200, &Value::Null)
    );
    assert_eq!(fixture.get(ALERTS).await, json!({ "items": [falling] }));
}

#[tokio::test]
async fn an_alert_that_breaks_its_rules_or_cannot_wait_is_refused() {
    let fixture = Fixture::start().await;
    let path = format!("{ALERTS}/{}", new_id());
    let required = json!([IS_REQUIRED]);
    let missing = json!({ "id": required, "instrumentId": required, "price": required });
    assert_fields(&fixture.post(ALERTS, &json!({})).await, &missing);
    let missing = json!({ "price": required });
    assert_fields(&fixture.put(&path, &json!({})).await, &missing);
    let not_valid = json!([IS_NOT_VALID]);
    for price in ["0", "-1", "1e3", "1,5", "", "0.0000000000000000001"] {
        let body = json!({ "id": "1", "instrumentId": "none", "price": price });
        let fields = json!({ "id": not_valid, "instrumentId": not_valid, "price": not_valid });
        assert_fields(&fixture.post(ALERTS, &body).await, &fields);
        let refused = fixture.put(&path, &json!({ "price": price })).await;
        assert_fields(&refused, &json!({ "price": not_valid }));
    }
    let mut late = fixture.alert("120");
    late["id"] = json!(uuid_at(NOW - Duration::days(91)).to_string());
    let late = fixture.post(ALERTS, &late).await;
    assert_fields(&late, &json!({ "id": not_valid }));

    let reached = fixture.post(ALERTS, &fixture.alert("100.0")).await;
    assert_error(&reached, 409, "ALERT_ALREADY_REACHED");
    for (instrument, status, code) in [
        (fixture.stock.id.to_string(), 409, "ALERT_NOT_AVAILABLE"),
        (fixture.gone.id.to_string(), 409, "ALERT_NOT_AVAILABLE"),
        (new_id(), 404, "INSTRUMENT_NOT_FOUND"),
    ] {
        let mut alert = fixture.alert("120");
        alert["instrumentId"] = json!(instrument);
        let refused = fixture.post(ALERTS, &alert).await;
        assert_error(&refused, status, code);
    }
    for _ in 0..50 {
        let made = fixture.post(ALERTS, &fixture.alert("120")).await;
        assert_eq!(made.status, 201);
    }
    let past = fixture.post(ALERTS, &fixture.alert("120")).await;
    assert_error(&past, 409, "ALERT_LIMIT_REACHED");
    // Without a quote of the last 15 minutes, nothing says which way.
    let old = sample_quote(fixture.bitcoin.id, 100, NOW - Duration::minutes(15));
    let silent = Arc::new(FakeMarkets::of(FakeInstruments::with([fixture
        .bitcoin
        .clone()])));
    silent.quotes.save(&[old]).await.unwrap();
    let client = TestClient::new(&app_over(&silent).0);
    let refused = send(&client, "POST", PRO, ALERTS, Some(&fixture.alert("120"))).await;
    assert_error(&refused, 503, "MARKETS_UNAVAILABLE");
}

#[tokio::test]
async fn each_route_that_makes_or_changes_says_it_needs_the_tracker_and_each_lists_its_codes() {
    let fixture = Fixture::start().await;
    let document = fixture.app.openapi();
    assert_eq!(metadata_problems(document), Vec::<String>::new());
    let document = serde_json::to_value(document).unwrap();
    let everyone = [
        "MARKETS_UNAVAILABLE",
        "PERMISSION_DENIED",
        "RATE_LIMITED",
        "TOKEN_EXPIRED",
        "UNAUTHENTICATED",
    ];
    let records = ["RECORD_DELETED", "RECORD_ID_TAKEN", "VALIDATION_FAILED"];
    let (list, alert) = (
        "/api/v1/watchlists/{watchlistId}",
        "/api/v1/price-alerts/{alertId}",
    );
    let judged = [
        "ALERT_ALREADY_REACHED",
        "ALERT_LIMIT_REACHED",
        "ALERT_NOT_AVAILABLE",
    ];
    for (path, method, own) in [
        (LISTS, "get", vec![]),
        (
            LISTS,
            "post",
            [
                &["INSTRUMENT_NOT_FOUND", "WATCHLIST_LIMIT_REACHED"],
                &records[..],
            ]
            .concat(),
        ),
        (
            list,
            "put",
            vec![
                "INSTRUMENT_NOT_FOUND",
                "VALIDATION_FAILED",
                "WATCHLIST_NOT_FOUND",
            ],
        ),
        (list, "delete", vec!["WATCHLIST_NOT_FOUND"]),
        (ALERTS, "get", vec![]),
        (
            ALERTS,
            "post",
            [&["INSTRUMENT_NOT_FOUND"], &records[..], &judged].concat(),
        ),
        (
            alert,
            "put",
            [&["ALERT_NOT_FOUND", "VALIDATION_FAILED"], &judged[..]].concat(),
        ),
        (alert, "delete", vec!["ALERT_NOT_FOUND"]),
    ] {
        let operation = &document["paths"][path][method];
        let (feature, plan) = match method {
            "get" | "delete" => ("none", &[][..]),
            _ => ("STOCK_TRACKER", &["PLAN_REQUIRED"][..]),
        };
        let mut codes = [&own[..], &everyone, plan].concat();
        codes.sort_unstable();
        assert_eq!(operation["x-error-codes"], json!(codes), "{method} {path}");
        assert_eq!(operation["x-plan-feature"], feature, "{method} {path}");
        let permission = match method {
            "get" => "markets:read",
            _ => "markets:write",
        };
        assert_eq!(operation["x-permission"], permission);
        assert_eq!(operation["tags"], json!(["markets"]));
    }
}

// The largest answer of the lists, which ADR-0014 holds to 64 KB compressed: 10 lists of 50 that
// between them hold the whole catalog, 62 instruments, each with a quote and a day of closes.
#[tokio::test]
async fn ten_lists_of_the_whole_catalog_stay_under_64_kb_compressed() {
    let coins: Vec<_> = (0..62)
        .map(|n| {
            let name = format!("Criptomoneda {n}");
            sample(&format!("C{n}-USD"), &name, InstrumentClass::Crypto)
        })
        .collect();
    let markets = Arc::new(FakeMarkets::of(FakeInstruments::with(coins.clone())));
    let mut state = 7;
    for (n, coin) in (0_i64..).zip(&coins) {
        let mut cents = 8_825_050 + n * 911_311;
        let mut bars = Vec::new();
        for back in (0..24).rev() {
            let figures = busy_figures(&mut cents, &mut state);
            let bar = Bar::new(BarInterval::Hour, NOW - Duration::hours(back), figures).unwrap();
            bars.push(InstrumentBar {
                instrument: coin.id,
                bar,
            });
        }
        markets.bars.save(&bars).await.unwrap();
        let figures = busy_figures(&mut cents, &mut state);
        let quote = MarketQuote {
            price: figures.close,
            high_24h: figures.high.into(),
            low_24h: figures.low.into(),
            volume_24h: figures.volume,
            quote_volume_24h: figures.open.into(),
            ..sample_quote(coin.id, 100, NOW)
        };
        markets.quotes.save(&[quote]).await.unwrap();
    }
    let client = TestClient::new(&app_over(&markets).0);
    for list in 0..10 {
        let held = coins.iter().cycle().skip(list * 13).take(50);
        let ids: Vec<_> = held.map(|coin| coin.id.to_string()).collect();
        let body = json!({ "id": new_id(), "name": format!("Lista {list}"), "instrumentIds": ids });
        let made = send(&client, "POST", PRO, LISTS, Some(&body)).await;
        assert_eq!(made.status, 201);
    }

    let request = TestRequest::new("GET", LISTS)
        .header("authorization", &format!("Bearer {PRO}"))
        .header("accept-encoding", "gzip");
    let read = client.send(request).await;

    assert_eq!(
        (read.status, read.header("content-encoding")),
        (200, Some("gzip"))
    );
    let compressed = read.bytes().len();
    println!("10 lists of the whole catalog are {compressed} bytes in gzip");
    // Over 8 KB, so that the numbers are not ones that compress to nothing.
    assert!((8_000..=64 * 1024).contains(&compressed), "{compressed}");
}
