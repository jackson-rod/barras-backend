//! What a person on Pro follows, over the routes of `barras-api` (BAR-57 plan, tasks 1 and 2),
//! in-process through `TestClient`, on the app `build_app` wires over Postgres: their lists of
//! instruments and their price alerts, which Lite is refused and which wait for whoever comes back to
//! Pro.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

#[allow(dead_code)] // shared with the tests of capital and of Home, which use the rest of it
mod support;

use barras_adapter_http::testing::TestRequest;
use barras_kernel::InstrumentId;
use serde_json::{Value, json};
use support::{ANA, App, BEA, assert_error};

/// Ids the migrations give: Bitstamp's Bitcoin and the next of its cryptos.
const BITCOIN: &str = "01a295e5-e000-7000-8000-0000000a0001";
const ANOTHER: &str = "01a295e5-e000-7000-8000-0000000a0002";

/// The token of `email` once they are on Pro: the plan is read when a token is given.
async fn on_pro(app: &App, email: &str) -> String {
    let session = app.sign_in_whole(email).await;
    app.postgres.psql(&format!(
        "INSERT INTO barras.billing_customers (user_id, customer_id, created_at, read_at) \
         SELECT id, gen_random_uuid(), now(), now() FROM barras.users WHERE email = '{email}'; \
         INSERT INTO barras.subscriptions (user_id, subscription_id, gives_access, ends_at, renews, \
             state, store, environment) \
         SELECT id, 'sub_month', true, now() + interval '30 days', false, 'active', 'app_store', \
             'production' FROM barras.users WHERE email = '{email}'"
    ));
    let old = session["accessToken"].as_str().unwrap();
    let refresh = json!({ "refreshToken": session["refreshToken"] });
    let refreshed = app.send("POST", "/auth/refresh", old, Some(refresh)).await;
    assert_eq!(refreshed.status, 200, "{}", refreshed.json());
    let token = &refreshed.json()["data"]["accessToken"];
    token.as_str().unwrap().to_owned()
}

/// Bitcoin is at `price` now.
fn quote(app: &App, price: &str) {
    app.postgres.psql(&format!(
        "INSERT INTO barras.quotes_latest \
         VALUES ('{BITCOIN}', {price}, -1.25, 89900, 87010.25, 1204.55, 106301244.12, now()) \
         ON CONFLICT (instrument_id) DO UPDATE SET price = EXCLUDED.price, at = EXCLUDED.at"
    ));
}

#[tokio::test]
async fn a_person_on_pro_keeps_lists_that_no_one_else_sees() {
    let app = App::start().await;
    let (ana, bea) = (on_pro(&app, ANA).await, on_pro(&app, BEA).await);
    quote(&app, "88250.5");
    let sent = app.identified(json!({ "name": "Cripto", "instrumentIds": [ANOTHER, BITCOIN] }));

    let made = app.post(&ana, "/watchlists", sent.clone()).await;
    assert_eq!(made, sent);
    let path = format!("/watchlists/{}", sent["id"].as_str().unwrap());
    let change = json!({ "name": "Todo", "instrumentIds": [BITCOIN, ANOTHER] });
    let changed = app.send("PUT", &path, &ana, Some(change)).await;
    assert_eq!(changed.status, 200, "{}", changed.json());
    let list = json!({ "id": sent["id"], "name": "Todo", "instrumentIds": [BITCOIN, ANOTHER] });
    let repeat = app.send("POST", "/watchlists", &ana, Some(sent)).await;
    assert_eq!((repeat.status, &repeat.json()["data"]), (200, &list));

    let read = app.get(&ana, "/watchlists").await;
    assert_eq!(read["lists"], json!([list]));
    let instruments = read["instruments"].as_array().unwrap();
    assert_eq!(instruments.len(), 2);
    let bitcoin = instruments
        .iter()
        .find(|one| one["instrument"]["id"] == BITCOIN);
    assert_eq!(bitcoin.unwrap()["quote"]["price"], "88250.5");
    assert_eq!(read["sources"][0]["source"], "Bitstamp");
    let none = json!({ "lists": [], "instruments": [], "sources": [] });
    assert_eq!(app.get(&bea, "/watchlists").await, none);
    let others = app.send("DELETE", &path, &bea, None).await;
    assert_error(&others, 404, "WATCHLIST_NOT_FOUND");

    let unknown = json!({ "name": "Otra", "instrumentIds": [InstrumentId::generate()
        .to_string()] });
    let unknown = app.identified(unknown);
    let refused = app.send("POST", "/watchlists", &ana, Some(unknown)).await;
    assert_error(&refused, 404, "INSTRUMENT_NOT_FOUND");
    let deleted = app.send("DELETE", &path, &ana, None).await;
    assert_eq!(deleted.status, 200);
    assert_eq!(app.get(&ana, "/watchlists").await, none);
}

#[tokio::test]
async fn a_person_on_pro_asks_to_be_told_of_a_price_and_turns_a_fired_alert_on_again() {
    let app = App::start().await;
    let (ana, bea) = (on_pro(&app, ANA).await, on_pro(&app, BEA).await);
    let sent = app.identified(json!({ "instrumentId": BITCOIN, "price": "90000.50" }));
    let post = |body: &Value| app.send("POST", "/price-alerts", &ana, Some(body.clone()));
    assert_error(&post(&sent).await, 503, "MARKETS_UNAVAILABLE");
    quote(&app, "88250.5");

    // What was refused claimed nothing, so the same id makes it now.
    let made = post(&sent).await;
    assert_eq!(made.status, 201, "{}", made.json());
    let made = made.json()["data"].take();
    assert_eq!(made["instrument"]["id"], BITCOIN);
    assert_eq!(made["price"], "90000.5");
    assert_eq!(made["direction"], "above");
    assert_eq!(made["state"], "waiting");

    // It fires as the job of `barras-ingest` marks it.
    quote(&app, "91000");
    app.postgres
        .psql("UPDATE barras.price_alerts SET state = 'fired', fired_at = now()");
    let repeat = post(&sent).await;
    assert_eq!(repeat.status, 200);
    assert_eq!(repeat.json()["data"]["state"], "fired");
    assert_eq!(repeat.json()["data"]["direction"], "above");
    assert!(repeat.json()["data"]["firedAt"].is_string());

    let path = format!("/price-alerts/{}", sent["id"].as_str().unwrap());
    let at = |price: &str| Some(json!({ "price": price }));
    let reached = app.send("PUT", &path, &ana, at("91000")).await;
    assert_error(&reached, 409, "ALERT_ALREADY_REACHED");
    let others = app.send("PUT", &path, &bea, at("90000.5")).await;
    assert_error(&others, 404, "ALERT_NOT_FOUND");
    let on = app.send("PUT", &path, &ana, at("90000.5")).await;
    assert_eq!(on.status, 200, "{}", on.json());
    let on = on.json()["data"].take();
    assert_eq!(
        (&on["state"], &on["direction"]),
        (&json!("waiting"), &json!("below"))
    );
    assert_eq!(
        app.get(&ana, "/price-alerts").await,
        json!({ "items": [on] })
    );
    assert_eq!(app.get(&bea, "/price-alerts").await, json!({ "items": [] }));

    let deleted = app.send("DELETE", &path, &ana, None).await;
    assert_eq!(deleted.status, 200);
    assert_error(&post(&sent).await, 409, "RECORD_DELETED");
}

#[tokio::test]
async fn whoever_loses_pro_reads_and_deletes_the_records_and_changes_none() {
    let app = App::start().await;
    let ana = on_pro(&app, ANA).await;
    let list = app.record(
        &ana,
        "/watchlists",
        json!({ "name": "Cripto", "instrumentIds": [] }),
    );
    let list = list.await;
    app.postgres
        .psql("UPDATE barras.subscriptions SET gives_access = false");
    let lite = app.sign_in(ANA).await;
    assert_eq!(app.get(&lite, "/watchlists").await["lists"], json!([list]));
    assert_eq!(app.get(&lite, "/price-alerts").await["items"], json!([]));
    let one = format!("/watchlists/{}", list["id"].as_str().unwrap());
    let change = json!({ "name": "Otra", "instrumentIds": [] });
    let refused = app.send("PUT", &one, &lite, Some(change)).await;
    assert_error(&refused, 403, "PLAN_REQUIRED");
    let deleted = app.send("DELETE", &one, &lite, None).await;
    assert_eq!(deleted.status, 200);
    assert_eq!(app.get(&lite, "/watchlists").await["lists"], json!([]));
}

/// Every instrument of the catalog quoted now, with a day of hours, every figure drawn with the
/// decimals a busy pair gives, so that none compresses for being like another; and the 10 lists of
/// 50 and the 200 alerts a person may have.
const THE_MOST: &str = "
INSERT INTO barras.quotes_latest
    (instrument_id, price, change_24h, high_24h, low_24h, volume_24h, quote_volume_24h, at)
SELECT id, base * 1.01, round((random() * 20 - 10)::numeric, 2), base * 1.05, base * 0.95,
       round((random() * 1000000)::numeric, 8), round((random() * 1000000000)::numeric, 8),
       now() - random() * interval '30 seconds'
FROM (SELECT id, round((random() * 90000 + 1)::numeric, 5) AS base FROM barras.instruments) AS drawn;
INSERT INTO barras.market_bars
    (instrument_id, interval, starts_at, open, high, low, close, volume)
SELECT id, '1h', date_trunc('hour', now()) - n * interval '1 hour', price, price * 1.1, price * 0.9,
       price, 1
FROM (SELECT id, n, round((random() * 90000 + 1)::numeric, 5) AS price
      FROM barras.instruments, generate_series(0, 47) AS n) AS drawn;
WITH made AS (
    INSERT INTO barras.watchlists (id, user_id, name, created_at, updated_at)
    SELECT uuidv7(), users.id, 'Lista ' || n, now(), now()
    FROM barras.users, generate_series(1, 10) AS n
    RETURNING id
)
INSERT INTO barras.watchlist_items (watchlist_id, position, instrument_id)
SELECT id, place, instrument_id
FROM (SELECT made.id, instruments.id AS instrument_id,
             row_number() OVER (PARTITION BY made.id ORDER BY random()) AS place
      FROM made, barras.instruments) AS drawn
WHERE place <= 50;
INSERT INTO barras.price_alerts (id, user_id, instrument_id, price, direction, state, turned_on_at,
                                 fired_at, created_at, updated_at)
SELECT uuidv7(), users.id, drawn.id, round((random() * 90000 + 1)::numeric, 5), 'above',
       CASE WHEN n <= 50 THEN 'waiting' ELSE 'fired' END, now(), CASE WHEN n > 50 THEN now() END,
       now(), now()
FROM barras.users, generate_series(1, 200) AS n
JOIN (SELECT id, row_number() OVER () AS place, count(*) OVER () AS size
      FROM barras.instruments) AS drawn ON drawn.place = 1 + n % drawn.size";

// ADR-0014 holds every answer to 64 KB compressed.
#[tokio::test]
async fn the_largest_lists_and_alerts_stay_under_64_kb_compressed() {
    let app = App::start().await;
    let ana = on_pro(&app, ANA).await;
    app.postgres.psql(THE_MOST);

    for (path, held, count) in [
        ("/watchlists", "lists", 10),
        ("/price-alerts", "items", 200),
    ] {
        assert_eq!(
            app.get(&ana, path).await[held].as_array().unwrap().len(),
            count
        );
        let request = TestRequest::new("GET", &format!("/api/v1{path}"))
            .header("authorization", &format!("Bearer {ana}"))
            .header("accept-encoding", "gzip");

        let response = app.client.send(request).await;

        assert_eq!(response.header("content-encoding"), Some("gzip"));
        let size = response.bytes().len();
        println!("{path}: {size} bytes in gzip");
        // Over 4 KB, so that what is measured is not an answer with nothing in it.
        assert!((4_000..64 * 1024).contains(&size), "{path}: {size}");
    }
    let lists = app.get(&ana, "/watchlists").await;
    let instruments = lists["instruments"].as_array().unwrap();
    println!("{} instruments; one: {}", instruments.len(), instruments[0]);
    assert!(instruments.len() > 50);
}
