//! The contract tests of Bitstamp's websocket (BAR-34 plan R8, S11): the provider against the
//! recording captured from the source, in `tests/fixtures/bitstamp_stream/`, and against frames
//! written here for what the capture never saw. They need no Docker, so they run in `just test`.

use std::env::temp_dir;
use std::net::Ipv4Addr;
use std::time::Duration;

use barras_testkit::{RecordedStream, SeedFolder};
use futures_util::{SinkExt, StreamExt};
use prometheus::Registry;
use serde_json::{Value, json};
use time::macros::datetime;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

use super::attempts;
use crate::{
    BitstampFrame, BitstampStream, BitstampTrade, BitstampTrades, ProviderMetrics, StreamSettings,
    StreamUrl,
};

fn provider_at(url: &str, settings: StreamSettings, registry: &Registry) -> BitstampStream {
    let metrics = ProviderMetrics::register(registry).unwrap();
    BitstampStream::new(&StreamUrl::parse(url).unwrap(), settings, &metrics).unwrap()
}

fn pairs(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

/// Every trade of `trades` until its connection ends well.
async fn all(trades: &mut BitstampTrades) -> Vec<BitstampTrade> {
    let mut all = Vec::new();
    while let Some(trade) = trades.next().await.unwrap() {
        all.push(trade);
    }
    all
}

/// A frame of a trade of a bitcoin at `price`, as the source writes one.
fn trade_at(price: u32) -> String {
    json!({
        "data": {
            "price_str": price.to_string(),
            "amount_str": "1.00",
            "microtimestamp": "1797911456088000",
        },
        "channel": "live_trades_btcusd",
        "event": "trade",
    })
    .to_string()
}

/// The provider's trades of `btcusd` from a source that sends `steps` once subscribed, then ends as
/// `end` says; with the source.
async fn trades_of(test: &str, steps: Vec<Value>, end: &str) -> (RecordedStream, BitstampTrades) {
    let subscribed = json!({
        "expect": { "event": "bts:subscribe", "data": { "channel": "live_trades_btcusd" } }
    });
    let steps: Vec<Value> = std::iter::once(subscribed).chain(steps).collect();
    let recording = json!({
        "origin": "Written by this test.",
        "connections": [{ "steps": steps, "end": end }],
    });
    let folder = SeedFolder::new(temp_dir(), test).with("recording.json", recording.to_string());
    let source = RecordedStream::start(folder.path().join("recording.json")).await;
    let trades = provider_at(source.url(), StreamSettings::default(), &Registry::new())
        // A pair of another form is left out: the source expects one subscription.
        .connect(&pairs(&["BTCUSD", "btcusd", "btc/usd"]))
        .await
        .unwrap();
    (source, trades)
}

#[tokio::test]
async fn subscribes_reads_the_trades_and_sends_the_heartbeat_the_source_answers() {
    let source = RecordedStream::start(format!(
        "{}/tests/fixtures/bitstamp_stream/trades.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await;
    let registry = Registry::new();
    let provider = provider_at(source.url(), StreamSettings::default(), &registry)
        .with_heartbeats_every(Duration::from_millis(500));

    let mut trades = provider
        .connect(&pairs(&["btcusd", "hypeusd", "ondousd"]))
        .await
        .unwrap();
    let trades = all(&mut trades).await;

    // The 17 trades before the heartbeat and the 4 after its answer.
    assert_eq!(trades.len(), 21);
    assert_eq!(
        trades[0],
        BitstampTrade {
            pair: "ondousd".to_owned(),
            price: "0.15081".to_owned(),
            amount: "10773.98".to_owned(),
            at: datetime!(2026-12-22 03:50:56.088 UTC),
        }
    );
    assert_eq!(trades[1].amount, "398.00");
    assert_eq!(trades[8].pair, "btcusd");
    assert_eq!(trades[8].price, "45779.99");
    assert_eq!(attempts(&registry, "bitstamp_stream"), ["succeeded 1"]);
}

#[tokio::test]
async fn an_error_and_an_event_it_does_not_know_are_passed_over() {
    let (_source, mut trades) = trades_of(
        "bitstamp-error",
        vec![
            json!({ "send": trade_at(1) }),
            json!({ "send": r#"{"event":"bts:error","channel":"","data":{"code":null,"message":"Bad subscription string."}}"# }),
            json!({ "send": r#"{"event":"bts:new","channel":7,"data":"any"}"# }),
            json!({ "send": trade_at(2) }),
        ],
        "close",
    )
    .await;

    let prices: Vec<String> = all(&mut trades)
        .await
        .into_iter()
        .map(|trade| trade.price)
        .collect();

    assert_eq!(prices, ["1", "2"]);
}

#[tokio::test]
async fn a_request_to_reconnect_ends_the_connection() {
    let (_source, mut trades) = trades_of(
        "bitstamp-reconnect",
        vec![
            json!({ "send": trade_at(1) }),
            json!({ "send": r#"{"event":"bts:request_reconnect","channel":"","data":""}"# }),
            json!({ "send": trade_at(2) }),
        ],
        "silence",
    )
    .await;

    assert_eq!(all(&mut trades).await.len(), 1);
    // For good.
    assert_eq!(trades.next().await.unwrap(), None);
}

#[tokio::test]
async fn a_drop_and_a_frame_it_cannot_read_are_failures_and_end_the_connection() {
    for (test, steps, code) in [
        ("bitstamp-drop", vec![], "PROVIDER_UNAVAILABLE"),
        (
            "bitstamp-unreadable",
            vec![json!({ "send": "s3cr3t" })],
            "PROVIDER_UNEXPECTED_RESPONSE",
        ),
    ] {
        let steps = std::iter::once(json!({ "send": trade_at(1) }))
            .chain(steps)
            .collect();
        let (_source, mut trades) = trades_of(test, steps, "drop").await;
        assert_eq!(trades.next().await.unwrap().unwrap().price, "1");

        let error = trades.next().await.unwrap_err();

        assert_eq!(error.code(), code);
        assert_eq!(trades.next().await.unwrap(), None);
    }
}

/// A source that sends `frames` to one connection, then only listens; and how many heartbeats it
/// has had, which it never answers.
async fn listening(frames: Vec<String>) -> (String, watch::Receiver<u32>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (counted, heartbeats) = watch::channel(0);
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
        for frame in frames {
            socket.send(Message::text(frame)).await.unwrap();
        }
        while let Some(Ok(message)) = socket.next().await {
            if message.to_text().unwrap() == r#"{"event":"bts:heartbeat"}"# {
                counted.send_modify(|count| *count += 1);
            }
        }
    });
    (url, heartbeats)
}

#[tokio::test]
async fn heartbeats_leave_while_nobody_asks_for_a_trade_and_no_trade_is_lost() {
    // More trades than wait to be taken.
    let (url, mut heartbeats) = listening((1..=1_100).map(trade_at).collect()).await;
    let mut trades = provider_at(&url, StreamSettings::default(), &Registry::new())
        .with_heartbeats_every(Duration::from_millis(20))
        .connect(&[])
        .await
        .unwrap();

    heartbeats.wait_for(|&count| count >= 3).await.unwrap();

    for price in 1..=1_100_u32 {
        let trade = trades.next().await.unwrap().unwrap();
        assert_eq!(trade.price, price.to_string());
    }
}

#[tokio::test]
async fn a_source_that_answers_no_heartbeat_did_not_answer_in_time() {
    let (url, _heartbeats) = listening(Vec::new()).await;
    let settings = StreamSettings {
        silence: Duration::from_millis(200),
        ..StreamSettings::default()
    };
    let mut trades = provider_at(&url, settings, &Registry::new())
        .with_heartbeats_every(Duration::from_millis(20))
        .connect(&[])
        .await
        .unwrap();

    let error = trades.next().await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_TIMEOUT");
}

#[tokio::test]
async fn dropping_the_trades_leaves_the_connection() {
    let (url, mut heartbeats) = listening(Vec::new()).await;
    let trades = provider_at(&url, StreamSettings::default(), &Registry::new())
        .connect(&[])
        .await
        .unwrap();

    drop(trades);

    // The source stops counting once its client has left.
    assert!(heartbeats.changed().await.is_err());
}

#[test]
fn a_trade_that_lacks_what_is_read_of_it_is_not_what_the_adapter_reads() {
    let whole = trade_at(1);
    assert!(matches!(
        BitstampFrame::read(&whole),
        Ok(BitstampFrame::Trade(_))
    ));
    for frame in [
        "",
        "[]",
        r#"{"channel":"live_trades_btcusd"}"#,
        &whole.replace("price_str", "price"),
        &whole.replace("\"1.00\"", "1.00"),
        &whole.replace("live_trades_btcusd", "order_book_btcusd"),
        &whole.replace("1797911456088000", "s3cr3t"),
        &whole.replace("1797911456088000", "9223372036854775807"),
    ] {
        let error = BitstampFrame::read(frame).unwrap_err();

        assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE", "{frame}");
        assert!(!format!("{error:?}").contains("s3cr3t"));
    }
}

#[test]
fn an_event_that_is_no_trade_is_read_by_its_name_alone() {
    for (frame, read) in [
        (
            r#"{"event":"bts:request_reconnect","channel":"","data":""}"#,
            BitstampFrame::Reconnect,
        ),
        (
            r#"{"event":"bts:error","channel":"","data":{"code":null}}"#,
            BitstampFrame::Error,
        ),
        (
            r#"{"event":"bts:subscription_succeeded","channel":"live_trades_btcusd","data":{}}"#,
            BitstampFrame::Other,
        ),
        (
            r#"{"event":"bts:heartbeat","channel":"","data":{"status":"success"}}"#,
            BitstampFrame::Other,
        ),
    ] {
        assert_eq!(BitstampFrame::read(frame).unwrap(), read, "{frame}");
    }
}

#[test]
fn it_names_its_source_and_its_debug_shows_the_host_alone() {
    let provider = provider_at(
        "wss://user:s3cr3t@ws.bitstamp.net/?key=s3cr3t",
        StreamSettings::default(),
        &Registry::new(),
    );

    assert_eq!(provider.attribution().source, "Bitstamp");
    let shown = format!("{provider:?}");
    assert!(shown.contains("ws.bitstamp.net"), "{shown}");
    assert!(!shown.contains("s3cr3t"), "{shown}");
}
