//! The trends are of no person (BAR-38 plan, task 5; ADR-0022), in-process through `TestClient`, on
//! the app `build_app` wires: two people who signed up and hold and star different things read one
//! list.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

#[allow(dead_code)] // shared with the tests of capital and of Home, which use the rest of it
mod support;

use barras_adapter_postgres::{DatabaseUrl, migrate};
use barras_testkit::PostgresContainer;
use serde_json::json;
use support::{ANA, App, BEA};
use time::OffsetDateTime;

/// Bitcoin's id, as the migration that lists Bitstamp's cryptos gives it.
const BITCOIN: &str = "01a295e5-e000-7000-8000-0000000a0001";

/// Opens an investment that follows the instrument, and stars it.
async fn hold_and_star(app: &App, token: &str, name: &str, instrument: &str) {
    let investment = json!({
        "name": name, "class": "crypto", "institution": "binance", "currency": "USD",
        "instrumentId": instrument
    });
    app.record(token, "/investments", investment).await;
    let star = format!("/me/favorites/{instrument}");
    assert_eq!(app.send("PUT", &star, token, None).await.status, 200);
}

#[tokio::test]
async fn two_people_who_hold_and_star_different_things_read_the_same_trends() {
    let postgres = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(postgres.url()).unwrap())
        .await
        .unwrap();
    // Bitcoin and Ether first, so that the list holds what each of the two has.
    postgres.psql(
        "INSERT INTO barras.trends (instrument_id, rank, score, reasons, computed_at) \
         SELECT id, row_number() OVER (ORDER BY symbol NOT IN ('BTC-USD', 'ETH-USD'), symbol), 50, '{VOLUME_SURGE}', now() \
         FROM barras.instruments WHERE class = 'crypto' AND delisted_at IS NULL",
    );
    let ether = postgres.psql("SELECT id FROM barras.instruments WHERE symbol = 'ETH-USD'");
    let app = App::start_on(postgres, OffsetDateTime::now_utc()).await;
    let (ana, bea) = (app.sign_in(ANA).await, app.sign_in(BEA).await);
    hold_and_star(&app, &ana, "Bitcoin", BITCOIN).await;
    hold_and_star(&app, &bea, "Ether", &ether).await;

    let (of_ana, of_bea) = (
        app.get(&ana, "/trends").await,
        app.get(&bea, "/trends").await,
    );

    let items = of_ana["items"].as_array().unwrap();
    assert_eq!(items.len(), 8);
    assert_eq!(items[0]["instrument"]["id"], BITCOIN);
    assert_eq!(items[1]["instrument"]["id"], ether);
    assert_eq!(of_ana, of_bea);
}
