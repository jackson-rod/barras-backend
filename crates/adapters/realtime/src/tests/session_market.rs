//! The market channels and the trends (spec §6.4, §6.5), on a fake socket and tokio's paused
//! clock: the symbols checked with one call to the quotes, the current quote first, at most one
//! tick a second per instrument and connection, always the newest, the latest trend first, and a
//! slow connection that only skips ticks.

use std::time::Duration;

use axum::extract::ws::Message;
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::ports::{FeedEvent, Trend};
use crate::session::{Admission, Ending};
use crate::tests::fake_socket::{FakeClient, start_session};
use crate::tests::fakes::{ALICE, BOB, Fixture, now, tick};

const SECOND: Duration = Duration::from_secs(1);

/// A session of `fixture`'s gateway, authenticated with `token`.
async fn authenticated(fixture: &Fixture, token: &str) -> (FakeClient, JoinHandle<Ending>) {
    let (mut client, session) = start_session(fixture, Admission::Open);
    client.send_json(json!({ "type": "auth", "token": token }));
    assert_eq!(client.next_json().await["type"], "ready");
    (client, session)
}

fn subscribe(channels: &[&str]) -> Value {
    json!({ "type": "subscribe", "channels": channels })
}

/// The `data.code` of an error event, after checking it is one.
fn error_code(event: &Value) -> String {
    assert_eq!(event["type"], "error", "{event}");
    event["data"]["code"].as_str().unwrap().to_owned()
}

/// The symbol and price of a tick event, after checking it is one.
fn quoted(event: &Value) -> (String, String) {
    assert_eq!(event["type"], "tick", "{event}");
    let symbol = event["data"]["symbol"].as_str().unwrap().to_owned();
    let price = event["data"]["quote"]["price"].as_str().unwrap().to_owned();
    (symbol, price)
}

fn pair(symbol: &str, price: &str) -> (String, String) {
    (symbol.to_owned(), price.to_owned())
}

/// Publishes ticks of `symbol` priced `1` to `count`, ten a second, from 50 ms on, off the whole
/// seconds; returns the price of each tick `client` received meanwhile, with when it came, until
/// 50 ms after the last was published.
async fn ten_a_second(
    fixture: &Fixture,
    client: &mut FakeClient,
    symbol: &str,
    count: u32,
) -> Vec<(String, Duration)> {
    let start = Instant::now();
    let step = Duration::from_millis(100);
    let mut received = Vec::new();
    for n in 1..=count + 1 {
        let at = start + Duration::from_millis(50) + step * (n - 1);
        loop {
            tokio::select! {
                biased;
                message = client.next() => {
                    let Some(Message::Text(text)) = message else {
                        panic!("expected a tick, got {message:?}");
                    };
                    let event: Value = serde_json::from_str(text.as_str()).unwrap();
                    received.push((quoted(&event).1, start.elapsed()));
                }
                () = tokio::time::sleep_until(at) => break,
            }
        }
        if n <= count {
            let price = n.to_string();
            fixture
                .publish(FeedEvent::Tick(tick(symbol, &price, SECOND)))
                .await;
        }
    }
    received
}

/// Sends a frame the session cannot read and checks that its answer is the next frame: a probe
/// that nothing else was sent before it.
async fn nothing_else_sent(client: &mut FakeClient) {
    client.send(Message::text("{"));
    assert_eq!(error_code(&client.next_json().await), "MALFORMED_FRAME");
}

#[tokio::test(start_paused = true)]
async fn a_new_subscriber_gets_the_nodes_newest_tick_first() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "400", Duration::ZERO));
    fixture
        .publish(FeedEvent::Tick(tick("BTC-COP", "412", SECOND)))
        .await;
    let (mut client, _session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["market:BTC-COP"]));

    let first = client.next_json().await;
    assert_eq!(quoted(&first), pair("BTC-COP", "412"));
    assert_eq!(first["ts"], "2027-01-15T08:00:01.000Z");
    nothing_else_sent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_quote_newer_than_the_nodes_tick_comes_first_instead() {
    let fixture = Fixture::new().await;
    // The node missed the instrument's later ticks, as while its subscription was down.
    fixture
        .publish(FeedEvent::Tick(tick("BTC-COP", "400", SECOND)))
        .await;
    fixture.quotes.know(tick("BTC-COP", "412", SECOND * 5));
    let (mut client, _session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["market:BTC-COP"]));

    let first = client.next_json().await;
    assert_eq!(quoted(&first), pair("BTC-COP", "412"));
    assert_eq!(first["ts"], "2027-01-15T08:00:05.000Z");
    nothing_else_sent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn without_a_tick_on_the_node_the_first_comes_from_the_quotes() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "400", Duration::ZERO));
    fixture
        .quotes
        .know(tick("ECOPETROL", "2400", Duration::ZERO));
    let (mut client, _session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["market:ECOPETROL", "market:BTC-COP"]));

    let mut firsts = vec![
        quoted(&client.next_json().await),
        quoted(&client.next_json().await),
    ];
    firsts.sort();
    assert_eq!(firsts, [pair("BTC-COP", "400"), pair("ECOPETROL", "2400")]);
    assert_eq!(fixture.quotes.calls(), [["BTC-COP", "ECOPETROL"]]);
}

#[tokio::test(start_paused = true)]
async fn a_symbol_without_a_latest_quote_refuses_the_whole_frame_without_a_close() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "400", Duration::ZERO));
    let (mut client, session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["market:BTC-COP", "market:NOPE", "trends"]));

    assert_eq!(error_code(&client.next_json().await), "UNKNOWN_CHANNEL");
    fixture
        .publish(FeedEvent::Tick(tick("BTC-COP", "412", SECOND)))
        .await;
    fixture.publish(FeedEvent::Trend(trend("0.9"))).await;
    tokio::time::sleep(SECOND * 2).await;
    nothing_else_sent(&mut client).await;
    assert!(!session.is_finished());
    assert_eq!(fixture.quotes.calls(), [["BTC-COP", "NOPE"]]);
}

#[tokio::test(start_paused = true)]
async fn quotes_that_cannot_be_read_refuse_the_frame_as_unknown_and_the_socket_stays() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "400", Duration::ZERO));
    fixture.quotes.fail();
    let (mut client, session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["market:BTC-COP"]));

    assert_eq!(error_code(&client.next_json().await), "UNKNOWN_CHANNEL");
    fixture
        .publish(FeedEvent::Tick(tick("BTC-COP", "412", SECOND)))
        .await;
    nothing_else_sent(&mut client).await;
    assert!(!session.is_finished());
}

#[tokio::test(start_paused = true)]
async fn the_quotes_are_asked_once_a_frame_for_its_new_symbols_alone() {
    let fixture = Fixture::new().await;
    for symbol in ["A", "B", "C"] {
        fixture.quotes.know(tick(symbol, "1", Duration::ZERO));
    }
    let (mut client, _session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["market:B", "market:A"]));
    let _ = (client.next_json().await, client.next_json().await);
    client.send_json(subscribe(&["market:A", "market:C"]));
    let _ = client.next_json().await;
    client.send_json(subscribe(&["market:A", "trends"]));
    client.send_json(subscribe(&["trends"]));
    nothing_else_sent(&mut client).await;

    assert_eq!(fixture.quotes.calls(), [vec!["A", "B"], vec!["C"]]);
}

#[tokio::test(start_paused = true)]
async fn more_than_50_market_channels_are_refused_before_the_quotes_are_asked() {
    let fixture = Fixture::new().await;
    let (mut client, session) = authenticated(&fixture, ALICE).await;
    let fifty_one: Vec<String> = (0..51).map(|n| format!("market:S{n}")).collect();

    client.send_json(json!({ "type": "subscribe", "channels": fifty_one }));

    assert_eq!(error_code(&client.next_json().await), "TOO_MANY_CHANNELS");
    assert!(fixture.quotes.calls().is_empty());
    assert!(!session.is_finished());
}

#[tokio::test(start_paused = true)]
async fn a_connection_on_50_market_channels_is_refused_a_51st() {
    let fixture = Fixture::new().await;
    for n in 0..51 {
        fixture
            .quotes
            .know(tick(&format!("S{n}"), "1", Duration::ZERO));
    }
    let (mut client, _session) = authenticated(&fixture, ALICE).await;
    let fifty: Vec<String> = (0..50).map(|n| format!("market:S{n}")).collect();
    client.send_json(json!({ "type": "subscribe", "channels": fifty }));
    for _ in 0..50 {
        assert_eq!(client.next_json().await["type"], "tick");
    }

    client.send_json(subscribe(&["market:S50"]));

    assert_eq!(error_code(&client.next_json().await), "TOO_MANY_CHANNELS");
    client.send_json(json!({ "type": "unsubscribe", "channels": ["market:S0"] }));
    client.send_json(subscribe(&["market:S50"]));
    assert_eq!(quoted(&client.next_json().await), pair("S50", "1"));
}

#[tokio::test(start_paused = true)]
async fn ticks_go_out_at_most_once_a_second_each_the_newest() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "0", Duration::ZERO));
    let (mut client, _session) = authenticated(&fixture, ALICE).await;
    client.send_json(subscribe(&["market:BTC-COP"]));
    assert_eq!(quoted(&client.next_json().await), pair("BTC-COP", "0"));

    let received = ten_a_second(&fixture, &mut client, "BTC-COP", 30).await;

    assert_eq!(
        received,
        [
            ("10".to_owned(), SECOND),
            ("20".to_owned(), SECOND * 2),
            ("30".to_owned(), SECOND * 3),
        ]
    );
    assert_eq!(fixture.ticks_dropped(), 27);
    assert_eq!(fixture.sent("tick"), 4);
}

#[tokio::test(start_paused = true)]
async fn a_tick_after_a_quiet_second_goes_out_at_once() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "0", Duration::ZERO));
    let (mut client, _session) = authenticated(&fixture, ALICE).await;
    client.send_json(subscribe(&["market:BTC-COP"]));
    let _first = client.next_json().await;
    tokio::time::sleep(SECOND * 5).await;
    let start = Instant::now();

    fixture
        .publish(FeedEvent::Tick(tick("BTC-COP", "1", SECOND)))
        .await;

    assert_eq!(quoted(&client.next_json().await), pair("BTC-COP", "1"));
    assert_eq!(start.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn each_instrument_has_its_own_second() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("A", "0", Duration::ZERO));
    fixture.quotes.know(tick("B", "0", Duration::ZERO));
    let (mut client, _session) = authenticated(&fixture, ALICE).await;
    client.send_json(subscribe(&["market:A"]));
    let _first = client.next_json().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    client.send_json(subscribe(&["market:B"]));
    let _first = client.next_json().await;
    let start = Instant::now();

    fixture
        .publish(FeedEvent::Tick(tick("A", "1", SECOND)))
        .await;
    fixture
        .publish(FeedEvent::Tick(tick("B", "1", SECOND)))
        .await;

    assert_eq!(quoted(&client.next_json().await), pair("A", "1"));
    assert_eq!(start.elapsed(), Duration::from_millis(500));
    assert_eq!(quoted(&client.next_json().await), pair("B", "1"));
    assert_eq!(start.elapsed(), SECOND);
}

#[tokio::test(start_paused = true)]
async fn ticks_are_never_replayed_a_late_subscriber_gets_the_newest_alone() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "0", Duration::ZERO));
    for n in 1..=5 {
        fixture
            .publish(FeedEvent::Tick(tick("BTC-COP", &n.to_string(), SECOND)))
            .await;
    }
    let (mut client, _session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["market:BTC-COP"]));

    assert_eq!(quoted(&client.next_json().await), pair("BTC-COP", "5"));
    tokio::time::sleep(SECOND * 3).await;
    nothing_else_sent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn leaving_a_market_channel_stops_its_ticks() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "0", Duration::ZERO));
    let (mut client, _session) = authenticated(&fixture, ALICE).await;
    client.send_json(subscribe(&["market:BTC-COP"]));
    let _first = client.next_json().await;

    client.send_json(json!({ "type": "unsubscribe", "channels": ["market:BTC-COP"] }));
    nothing_else_sent(&mut client).await;
    fixture
        .publish(FeedEvent::Tick(tick("BTC-COP", "1", SECOND)))
        .await;
    tokio::time::sleep(SECOND * 2).await;

    nothing_else_sent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_client_that_reads_nothing_holds_neither_the_node_nor_another_connection() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "0", Duration::ZERO));
    let (mut alice, alice_session) = authenticated(&fixture, ALICE).await;
    let (mut bob, _bob_session) = authenticated(&fixture, BOB).await;
    for client in [&mut alice, &mut bob] {
        client.send_json(subscribe(&["market:BTC-COP"]));
        let _first = client.next_json().await;
    }

    alice.stall();
    let received = ten_a_second(&fixture, &mut bob, "BTC-COP", 30).await;

    let prices: Vec<&str> = received.iter().map(|(price, _)| price.as_str()).collect();
    assert_eq!(prices, ["10", "20", "30"]);
    assert!(!alice_session.is_finished());
}

#[tokio::test(start_paused = true)]
async fn the_trends_send_the_newest_first_then_each_change() {
    let fixture = Fixture::new().await;
    fixture.publish(FeedEvent::Trend(trend("0.1"))).await;
    fixture.publish(FeedEvent::Trend(trend("0.2"))).await;
    let (mut client, _session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["trends"]));

    let first = client.next_json().await;
    assert_eq!(first["type"], "trend");
    assert_eq!(
        first["data"],
        json!([{ "symbol": "ECOPETROL", "score": "0.2" }])
    );
    let start = Instant::now();
    fixture.publish(FeedEvent::Trend(trend("0.3"))).await;
    let next = client.next_json().await;
    assert_eq!(next["data"][0]["score"], "0.3");
    assert_eq!(start.elapsed(), Duration::ZERO);
    assert!(fixture.quotes.calls().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_trends_without_a_trend_on_the_node_send_nothing_first() {
    let fixture = Fixture::new().await;
    let (mut client, _session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["trends"]));
    nothing_else_sent(&mut client).await;
    fixture.publish(FeedEvent::Trend(trend("0.4"))).await;

    let first = client.next_json().await;
    assert_eq!(first["data"][0]["score"], "0.4");
}

#[tokio::test(start_paused = true)]
async fn the_ticks_and_trends_sent_are_counted_by_type() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "0", Duration::ZERO));
    fixture.publish(FeedEvent::Trend(trend("0.1"))).await;
    let (mut client, _session) = authenticated(&fixture, ALICE).await;

    client.send_json(subscribe(&["market:BTC-COP", "trends"]));
    let _ = (client.next_json().await, client.next_json().await);
    fixture
        .publish(FeedEvent::Tick(tick("BTC-COP", "1", SECOND)))
        .await;
    let _ = client.next_json().await;

    assert_eq!(fixture.sent("tick"), 2);
    assert_eq!(fixture.sent("trend"), 1);
    assert_eq!(fixture.sent("ready"), 1);
    assert_eq!(fixture.ticks_dropped(), 0);
}

fn trend(score: &str) -> Trend {
    Trend {
        at: now(),
        data: json!([{ "symbol": "ECOPETROL", "score": score }]),
    }
}
