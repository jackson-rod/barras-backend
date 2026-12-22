//! The recorded stream (BAR-34 plan S10), reached with the testkit's websocket client: the steps of
//! a recording in order, each way it ends a connection, and the failure of a test whose client
//! sends what the recording does not expect.
#![allow(clippy::unwrap_used, clippy::expect_used)] // the helpers of a test crate: a step that fails must stop its test

use std::time::Duration;

use barras_testkit::{RecordedStream, SeedFolder, WebSocketClient};
use serde_json::json;

const SOON: Duration = Duration::from_secs(5);

/// The stream of a recording of `connections`, written in a folder of the test `test`.
async fn playing(test: &str, connections: &str) -> RecordedStream {
    let recording =
        format!(r#"{{ "origin": "Written by this test.", "connections": {connections} }}"#);
    let folder =
        SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), test).with("recording.json", recording);
    RecordedStream::start(folder.path().join("recording.json")).await
}

#[tokio::test]
async fn plays_its_steps_in_order_then_closes() {
    let stream = playing(
        "recorded-stream-steps",
        r#"[{
            "steps": [
                { "expect": { "event": "subscribe", "channel": "a" } },
                { "send": "{\"n\": 1}" },
                { "sendInFrames": ["{\"n\"", ": 2", "}"] },
                { "ping": "still there" },
                { "send": "{\"n\": 3}" }
            ],
            "end": "close"
        }]"#,
    )
    .await;
    assert!(
        stream.url().starts_with("ws://127.0.0.1:"),
        "{}",
        stream.url()
    );
    let mut client = WebSocketClient::connect(stream.url()).await;

    client
        .send_text(r#"{ "channel": "a",   "event": "subscribe" }"#)
        .await;

    for n in 1..=3 {
        assert_eq!(client.next_json(SOON).await, json!({ "n": n }));
    }
    assert_eq!(client.next_close(SOON).await.code, 1005);
}

#[tokio::test]
async fn plays_each_connection_to_the_next_client() {
    let stream = playing(
        "recorded-stream-connections",
        r#"[
            { "steps": [{ "send": "1" }], "end": "drop" },
            { "steps": [{ "send": "2" }], "end": "silence" }
        ]"#,
    )
    .await;

    for n in 1..=2 {
        let mut client = WebSocketClient::connect(stream.url()).await;
        assert_eq!(client.next_json(SOON).await, json!(n));
    }
}

/// Connects to `stream`, sends `text`, and waits until the stream has read it: it drops the
/// connection at the first frame it does not expect.
async fn send_the_unexpected(stream: &RecordedStream, text: &str) {
    let mut client = WebSocketClient::connect(stream.url()).await;
    client.send_text(text).await;
    // The client fails its test when the connection ends, here a task's.
    let ended = tokio::spawn(async move { client.next_json(SOON).await }).await;
    assert!(ended.is_err());
}

#[tokio::test]
#[should_panic(expected = "where it expects")]
async fn a_frame_other_than_the_one_expected_fails_the_test() {
    let stream = playing(
        "recorded-stream-other",
        r#"[{ "steps": [{ "expect": { "event": "a" } }], "end": "silence" }]"#,
    )
    .await;

    send_the_unexpected(&stream, r#"{"event":"b"}"#).await;
}

#[tokio::test]
#[should_panic(expected = "past the last step")]
async fn a_frame_past_the_last_step_fails_the_test() {
    let stream = playing(
        "recorded-stream-past",
        r#"[{ "steps": [], "end": "silence" }]"#,
    )
    .await;

    send_the_unexpected(&stream, "{}").await;
}

#[tokio::test]
#[should_panic(expected = "a connection past the last it holds")]
async fn a_connection_past_the_last_fails_the_test() {
    let stream = playing("recorded-stream-none", "[]").await;

    send_the_unexpected(&stream, "{}").await;
}

#[tokio::test]
#[should_panic(expected = "holds no origin")]
async fn a_recording_that_does_not_say_where_it_comes_from_is_refused() {
    let folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), "recorded-stream-origin")
        .with("recording.json", r#"{ "origin": " ", "connections": [] }"#);

    RecordedStream::start(folder.path().join("recording.json")).await;
}
