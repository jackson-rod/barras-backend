//! The market channels and the trends on a real socket, as a client meets them (spec §6.4,
//! §6.5): the current quote first, then the ticks the node's feed brings, at most one a second.

use std::time::Duration;

use barras_testkit::WebSocketClient;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::ports::{FeedEvent, Trend};
use crate::tests::fakes::{ALICE, Fixture, now, tick};
use crate::tests::served::serve;

/// Long enough for anything the gateway sends at once, and for a tick held back a second.
const SOON: Duration = Duration::from_secs(5);

/// A client of `fixture`'s gateway, served on a real socket, authenticated as Alice.
async fn authenticated(fixture: &Fixture) -> WebSocketClient {
    let url = serve(&fixture.gateway).await;
    let mut client = WebSocketClient::connect(&url).await;
    client
        .send_json(&json!({ "type": "auth", "token": ALICE }))
        .await;
    assert_eq!(client.next_json(SOON).await["type"], "ready");
    client
}

fn price(event: &Value) -> &str {
    assert_eq!(event["type"], "tick", "{event}");
    event["data"]["quote"]["price"].as_str().unwrap()
}

#[tokio::test]
async fn a_subscriber_gets_the_current_quote_then_the_next_tick_a_second_later_at_most() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "400", Duration::ZERO));
    let mut client = authenticated(&fixture).await;

    client
        .send_json(&json!({ "type": "subscribe", "channels": ["market:BTC-COP"] }))
        .await;

    assert_eq!(price(&client.next_json(SOON).await), "400");
    let first_at = Instant::now();
    fixture
        .publish(FeedEvent::Tick(tick("BTC-COP", "401", Duration::ZERO)))
        .await;
    fixture
        .publish(FeedEvent::Tick(tick("BTC-COP", "402", Duration::ZERO)))
        .await;
    assert_eq!(price(&client.next_json(SOON).await), "402");
    // The second's rest began before the current quote went out, a moment before it arrived
    // here, which a busy machine stretches: the newest value alone shows the coalescing, and this
    // that the tick was held back.
    assert!(
        first_at.elapsed() >= Duration::from_millis(500),
        "{:?}",
        first_at.elapsed()
    );
    client.close().await;
}

#[tokio::test]
async fn an_unknown_symbol_is_refused_and_the_socket_stays() {
    let fixture = Fixture::new().await;
    let mut client = authenticated(&fixture).await;

    client
        .send_json(&json!({ "type": "subscribe", "channels": ["market:NOPE"] }))
        .await;

    let refusal = client.next_json(SOON).await;
    assert_eq!(refusal["data"], json!({ "code": "UNKNOWN_CHANNEL" }));
    client
        .send_json(&json!({ "type": "subscribe", "channels": ["trends"] }))
        .await;
    fixture
        .publish(FeedEvent::Trend(Trend {
            at: now(),
            data: json!([{ "symbol": "ECOPETROL", "score": "0.91" }]),
        }))
        .await;
    let trend = client.next_json(SOON).await;
    assert_eq!(trend["type"], "trend");
    client.close().await;
}
