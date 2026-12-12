//! The recorded source of the providers' contract tests: it answers the exchanges of its recording,
//! each once and in order, and fails the test on a request it holds no exchange for, or on an
//! exchange no request asked for.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::path::PathBuf;
use std::time::{Duration, Instant};

use barras_testkit::{RecordedSource, SeedFolder};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// An answer, as read off the socket.
struct Answer {
    status: u16,
    /// Each header line, in lower case.
    headers: Vec<String>,
    body: Vec<u8>,
}

/// Sends `GET <target>` to `source` over HTTP/1.1, and reads the whole answer.
async fn get(source: &RecordedSource, target: &str) -> Answer {
    let url = source.url();
    let address = url.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!("GET {target} HTTP/1.1\r\nhost: {address}\r\nconnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();

    let end_of_head = answer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let head = String::from_utf8(answer[..end_of_head].to_vec()).unwrap();
    let mut lines = head.lines();
    let status = lines.next().unwrap().split(' ').nth(1).unwrap();
    Answer {
        status: status.parse().unwrap(),
        headers: lines.map(str::to_ascii_lowercase).collect(),
        body: answer[end_of_head + 4..].to_vec(),
    }
}

/// A recording of one exchange, `GET /v1/items?page=1` answered 200 with `{"items": []}`, in a
/// folder of the test `test`; and its path.
fn one_exchange(test: &str) -> (SeedFolder, PathBuf) {
    let folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), test)
        .with(
            "recording.json",
            r#"{
                "origin": "Written by this test.",
                "exchanges": [
                    {
                        "request": { "method": "GET", "path": "/v1/items", "query": "page=1" },
                        "response": { "status": 200, "body": "items.json" }
                    }
                ]
            }"#,
        )
        .with("items.json", r#"{"items": []}"#);
    let recording = folder.path().join("recording.json");
    (folder, recording)
}

#[tokio::test]
async fn the_source_listens_on_a_port_of_127_0_0_1() {
    let (_folder, recording) = one_exchange("recorded-source-address");
    let source = RecordedSource::start(recording).await;

    assert!(
        source.url().starts_with("http://127.0.0.1:"),
        "{}",
        source.url()
    );
    get(&source, "/v1/items?page=1").await;
}

#[tokio::test]
async fn the_exchanges_answer_their_request_once_each_in_the_recording_s_order() {
    let folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), "recorded-source-order")
        .with(
            "recording.json",
            r#"{
                "origin": "Written by this test.",
                "exchanges": [
                    {
                        "request": { "method": "GET", "path": "/v1/items", "query": "page=1" },
                        "response": { "status": 503 }
                    },
                    {
                        "request": { "method": "GET", "path": "/v1/items", "query": "page=1" },
                        "response": {
                            "status": 200,
                            "headers": { "content-type": "application/json", "x-source": "recorded" },
                            "body": "items.json"
                        }
                    }
                ]
            }"#,
        )
        .with("items.json", r#"{"items": []}"#);
    let source = RecordedSource::start(folder.path().join("recording.json")).await;

    let first = get(&source, "/v1/items?page=1").await;
    let second = get(&source, "/v1/items?page=1").await;

    assert_eq!(first.status, 503);
    assert!(first.body.is_empty());
    assert_eq!(second.status, 200);
    assert!(
        second
            .headers
            .contains(&"content-type: application/json".to_owned())
    );
    assert!(second.headers.contains(&"x-source: recorded".to_owned()));
    assert_eq!(second.body, br#"{"items": []}"#);
}

#[tokio::test]
async fn an_answer_is_held_back_as_long_as_the_recording_says() {
    let folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), "recorded-source-delay").with(
        "recording.json",
        r#"{
            "origin": "Written by this test.",
            "exchanges": [
                {
                    "request": { "method": "GET", "path": "/slow" },
                    "response": { "status": 204, "delayMs": 300 }
                }
            ]
        }"#,
    );
    let source = RecordedSource::start(folder.path().join("recording.json")).await;

    let started = Instant::now();
    let answer = get(&source, "/slow").await;

    assert_eq!(answer.status, 204);
    assert!(started.elapsed() >= Duration::from_millis(300));
}

#[tokio::test]
#[should_panic(expected = "Verifications failed")]
async fn a_request_the_recording_holds_no_exchange_for_fails_the_test() {
    let (_folder, recording) = one_exchange("recorded-source-stray");
    let source = RecordedSource::start(recording).await;

    let stray = get(&source, "/v1/items?page=2").await;
    get(&source, "/v1/items?page=1").await;

    assert_eq!(stray.status, 404);
    // Dropping the source fails the test.
}

#[tokio::test]
#[should_panic(expected = "Verifications failed")]
async fn a_request_past_the_recorded_exchanges_fails_the_test() {
    let (_folder, recording) = one_exchange("recorded-source-past");
    let source = RecordedSource::start(recording).await;

    get(&source, "/v1/items?page=1").await;
    let again = get(&source, "/v1/items?page=1").await;

    assert_eq!(again.status, 404);
}

#[tokio::test]
#[should_panic(expected = "Verifications failed")]
async fn an_exchange_no_request_asked_for_fails_the_test() {
    let (_folder, recording) = one_exchange("recorded-source-unasked");

    drop(RecordedSource::start(recording).await);
}

#[tokio::test]
#[should_panic(expected = "holds no origin")]
async fn a_recording_that_does_not_say_where_it_comes_from_is_refused() {
    let folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), "recorded-source-origin")
        .with("recording.json", r#"{ "origin": " ", "exchanges": [] }"#);

    RecordedSource::start(folder.path().join("recording.json")).await;
}
