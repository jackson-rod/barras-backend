//! What keeps a socket honest, on a real socket (spec §6.7, §6.8; plan, refinement 4): the close
//! of a silent client, the limit of 16 KiB on a frame and on a message, and the close after three
//! frames the gateway cannot read.

use std::time::Duration;

use barras_testkit::WebSocketClient;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::session::Timings;
use crate::tests::fakes::{ALICE, ALICE_EXPIRES_IN, Fixture};
use crate::tests::served::serve;

/// Long enough for anything the gateway sends at once.
const SOON: Duration = Duration::from_secs(5);

/// The limit on a client's frame and message.
const LIMIT: usize = 16 * 1024;

/// The `data.code` of an error event, after checking it is one.
fn error_code(event: &Value) -> &str {
    assert_eq!(event["type"], "error", "{event}");
    event["data"]["code"].as_str().unwrap()
}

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

#[tokio::test]
async fn a_silent_client_is_closed_with_4408() {
    // No ping before the silence limit, which the client would answer.
    let idle = Duration::from_millis(300);
    let timings = Timings {
        ping_every: Duration::from_secs(60),
        idle,
        ..Timings::SPEC
    };
    let fixture = Fixture::with(timings, ALICE_EXPIRES_IN).await;
    let url = serve(&fixture.gateway).await;
    let mut client = WebSocketClient::connect(&url).await;
    // Before the auth frame, the last the client sends, from whose arrival the server counts the
    // silence.
    let start = Instant::now();
    client
        .send_json(&json!({ "type": "auth", "token": ALICE }))
        .await;
    assert_eq!(client.next_json(SOON).await["type"], "ready");

    let close = client.next_close(SOON).await;

    assert!(start.elapsed() >= idle, "{:?}", start.elapsed());
    assert_eq!(close.code, 4408);
}

#[tokio::test]
async fn a_frame_over_16_kib_is_closed_with_1009() {
    let fixture = Fixture::new().await;
    let mut client = authenticated(&fixture).await;

    client.send_text(&"a".repeat(LIMIT + 1)).await;

    assert_eq!(client.next_close(SOON).await.code, 1009);
}

#[tokio::test]
async fn a_message_over_16_kib_in_frames_under_it_is_closed_with_1009() {
    let fixture = Fixture::new().await;
    let mut client = authenticated(&fixture).await;

    client
        .send_text_in_frames(&"a".repeat(24 * 1024), 8 * 1024)
        .await;

    assert_eq!(client.next_close(SOON).await.code, 1009);
}

#[tokio::test]
async fn a_frame_of_16_kib_is_read() {
    let fixture = Fixture::new().await;
    let mut client = authenticated(&fixture).await;

    client.send_text(&"a".repeat(LIMIT)).await;

    assert_eq!(error_code(&client.next_json(SOON).await), "MALFORMED_FRAME");
    client.close().await;
}

#[tokio::test]
async fn three_frames_in_a_row_it_cannot_read_are_closed_with_1008() {
    let fixture = Fixture::new().await;
    let mut client = authenticated(&fixture).await;

    client.send_text("{not json").await;
    client.send_binary(b"{}").await;
    client.send_json(&json!({ "type": "hello" })).await;

    for _ in 0..3 {
        let answer = client.next_json(SOON).await;
        assert_eq!(answer["data"], json!({ "code": "MALFORMED_FRAME" }));
    }
    assert_eq!(client.next_close(SOON).await.code, 1008);
}

#[tokio::test]
async fn a_client_that_sends_messages_beyond_its_budget_is_closed_with_1008() {
    let fixture = Fixture::new().await;
    let mut client = authenticated(&fixture).await;

    for _ in 0..70 {
        client
            .send_json(&json!({ "type": "subscribe", "channels": ["trends"] }))
            .await;
    }

    let close = client.next_close(SOON).await;
    assert_eq!(close.code, 1008);
    assert_eq!(
        close.reason,
        crate::close::CloseReason::TooManyMessages.meaning()
    );
}
