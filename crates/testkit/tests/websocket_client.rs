//! The websocket client of the tests, against servers of these tests' own, written with the
//! protocol crate the client speaks: what it sends, what it reads, how it reads a close and a
//! refused upgrade.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::future::Future;
use std::time::Duration;

use barras_testkit::{ConnectError, WebSocketClient};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::frame::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::{WebSocketConfig, frame::coding::CloseCode};
use tokio_tungstenite::tungstenite::{Error, Message};

/// Long enough for anything a server of these tests sends at once.
const SOON: Duration = Duration::from_secs(5);

/// The server side of one connection.
type ServerSocket = WebSocketStream<TcpStream>;

/// The URL of a server on a port of `127.0.0.1` that upgrades one connection, with the limits of
/// `config`, and hands its socket to `session`.
async fn serve_one<F, Fut>(config: Option<WebSocketConfig>, session: F) -> String
where
    F: FnOnce(ServerSocket) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/realtime", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let socket = tokio_tungstenite::accept_async_with_config(tcp, config)
            .await
            .unwrap();
        session(socket).await;
    });
    url
}

/// What the server received next, described as JSON, which it sends back: the kind of the
/// message and its text, or the length of its bytes.
fn described(message: Message) -> Value {
    match message {
        Message::Text(text) => json!({ "kind": "text", "text": text.as_str() }),
        Message::Binary(bytes) => json!({ "kind": "binary", "bytes": bytes.len() }),
        other => json!({ "kind": format!("{other:?}") }),
    }
}

/// A server that answers each message it receives with its description, until the connection
/// ends.
async fn describe_each(mut socket: ServerSocket) {
    while let Some(Ok(message)) = socket.next().await {
        let answer = Message::text(described(message).to_string());
        if socket.send(answer).await.is_err() {
            return;
        }
    }
}

#[tokio::test]
async fn a_json_frame_goes_out_as_one_text_frame_and_a_json_answer_comes_back_parsed() {
    let url = serve_one(None, describe_each).await;
    let mut client = WebSocketClient::connect(&url).await;

    client
        .send_json(&json!({ "type": "auth", "token": "t-1" }))
        .await;

    let answer = client.next_json(SOON).await;
    assert_eq!(answer["kind"], "text");
    let sent: Value = serde_json::from_str(answer["text"].as_str().unwrap()).unwrap();
    assert_eq!(sent, json!({ "type": "auth", "token": "t-1" }));
}

#[tokio::test]
async fn raw_text_and_binary_frames_go_out_as_they_are() {
    let url = serve_one(None, describe_each).await;
    let mut client = WebSocketClient::connect(&url).await;

    client.send_text("{not json").await;
    client.send_binary(&[0, 159, 146, 150]).await;

    assert_eq!(
        client.next_json(SOON).await,
        json!({ "kind": "text", "text": "{not json" })
    );
    assert_eq!(
        client.next_json(SOON).await,
        json!({ "kind": "binary", "bytes": 4 })
    );
}

#[tokio::test]
async fn a_text_cut_into_frames_arrives_as_one_message() {
    let url = serve_one(None, describe_each).await;
    let mut client = WebSocketClient::connect(&url).await;
    let text = "abcdefghij".repeat(2_000);

    client.send_text_in_frames(&text, 8 * 1024).await;

    let answer = client.next_json(SOON).await;
    assert_eq!(answer["text"].as_str().map(str::len), Some(20_000));
}

#[tokio::test]
async fn a_frame_over_the_servers_limit_is_sent_and_the_servers_close_is_read() {
    let limit = WebSocketConfig::default().max_frame_size(Some(16 * 1024));
    let url = serve_one(Some(limit), |mut socket| async move {
        let refused = socket.next().await;
        assert!(
            matches!(refused, Some(Err(Error::Capacity(_)))),
            "{refused:?}"
        );
        let close = CloseFrame {
            code: CloseCode::Size,
            reason: "too big".into(),
        };
        socket.send(Message::Close(Some(close))).await.unwrap();
    })
    .await;
    let mut client = WebSocketClient::connect(&url).await;

    client.send_text(&"a".repeat(16 * 1024 + 1)).await;

    let close = client.next_close(SOON).await;
    assert_eq!(close.code, 1009);
    assert_eq!(close.reason, "too big");
}

#[tokio::test]
async fn a_close_is_read_with_its_code_and_reason_and_answered() {
    let (answered, answer) = oneshot::channel();
    let url = serve_one(None, |mut socket| async move {
        let close = CloseFrame {
            code: CloseCode::from(4401),
            reason: "unauthenticated".into(),
        };
        socket.send(Message::Close(Some(close))).await.unwrap();
        let reply = socket.next().await;
        let _ = answered.send(matches!(reply, Some(Ok(Message::Close(_)))));
    })
    .await;
    let mut client = WebSocketClient::connect(&url).await;

    let close = client.next_close(SOON).await;

    assert_eq!(close.code, 4401);
    assert_eq!(close.reason, "unauthenticated");
    assert!(answer.await.unwrap(), "the client did not answer the close");
}

#[tokio::test]
async fn a_ping_is_answered_and_never_taken_for_a_frame() {
    let (ponged, pong) = oneshot::channel();
    let url = serve_one(None, |mut socket| async move {
        socket.send(Message::Ping("p-1".into())).await.unwrap();
        socket
            .send(Message::text(r#"{"after":"ping"}"#))
            .await
            .unwrap();
        let reply = socket.next().await;
        let answered = matches!(&reply, Some(Ok(Message::Pong(data))) if data.as_ref() == b"p-1");
        let _ = ponged.send(answered);
    })
    .await;
    let mut client = WebSocketClient::connect(&url).await;

    let frame = client.next_json(SOON).await;

    assert_eq!(frame, json!({ "after": "ping" }));
    assert!(pong.await.unwrap(), "the client did not answer the ping");
}

#[tokio::test]
async fn the_client_closes_with_a_normal_close() {
    let (closed, close) = oneshot::channel();
    let url = serve_one(None, |mut socket| async move {
        let frame = match socket.next().await {
            Some(Ok(Message::Close(frame))) => frame.map(|frame| u16::from(frame.code)),
            _ => None,
        };
        let _ = closed.send(frame);
    })
    .await;
    let client = WebSocketClient::connect(&url).await;

    client.close().await;

    assert_eq!(close.await.unwrap(), Some(1000));
}

/// Refuses an upgrade as a rate limit would: 429, `Retry-After: 7`, and a body.
#[allow(clippy::result_large_err)] // tungstenite's server callback: its signature takes the refusal by value
fn refuse_as_too_many(_: &Request, _: Response) -> Result<Response, ErrorResponse> {
    let mut refusal = ErrorResponse::new(Some("slow down".to_owned()));
    *refusal.status_mut() = StatusCode::TOO_MANY_REQUESTS;
    refusal
        .headers_mut()
        .insert("retry-after", "7".parse().unwrap());
    Err(refusal)
}

#[tokio::test]
async fn a_refused_upgrade_gives_its_status_headers_and_body() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/realtime", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let _ = tokio_tungstenite::accept_hdr_async(tcp, refuse_as_too_many).await;
    });

    let refused = WebSocketClient::try_connect(&url).await;

    let Err(ConnectError::Refused(refusal)) = refused else {
        panic!("the upgrade was not refused: {:?}", refused.err());
    };
    assert_eq!(refusal.status, 429);
    assert_eq!(refusal.header("Retry-After"), Some("7"));
    assert_eq!(refusal.header("x-absent"), None);
    assert_eq!(refusal.body, b"slow down");
}

#[tokio::test]
async fn a_connection_that_cannot_be_made_is_a_failure_not_a_refusal() {
    let port = barras_testkit::closed_port();

    let failed = WebSocketClient::try_connect(&format!("ws://127.0.0.1:{port}/realtime")).await;

    assert!(
        matches!(failed, Err(ConnectError::Failed(_))),
        "{:?}",
        failed.err()
    );
}

#[tokio::test]
#[should_panic(expected = "expected a JSON frame")]
async fn waiting_for_a_json_frame_fails_on_a_close() {
    let url = serve_one(None, |mut socket| async move {
        let _ = socket.send(Message::Close(None)).await;
        let _ = socket.next().await;
    })
    .await;
    let mut client = WebSocketClient::connect(&url).await;

    client.next_json(SOON).await;
}

#[tokio::test]
#[should_panic(expected = "nothing came within")]
async fn waiting_for_a_json_frame_fails_when_nothing_comes_in_time() {
    let url = serve_one(None, |mut socket| async move {
        let _ = socket.next().await;
    })
    .await;
    let mut client = WebSocketClient::connect(&url).await;

    client.next_json(Duration::from_millis(50)).await;
}

#[tokio::test]
#[should_panic(expected = "expected a close frame")]
async fn waiting_for_a_close_fails_on_a_data_frame() {
    let url = serve_one(None, |mut socket| async move {
        socket.send(Message::text("{}")).await.unwrap();
        let _ = socket.next().await;
    })
    .await;
    let mut client = WebSocketClient::connect(&url).await;

    client.next_close(SOON).await;
}
