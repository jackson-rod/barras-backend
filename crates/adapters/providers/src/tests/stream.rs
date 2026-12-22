//! The stream of the template (BAR-34 plan S9), against recorded streams and, where a recording
//! has no word for it, a server of the test's own. They need no Docker, so they run in `just test`.

use std::env::temp_dir;
use std::error::Error as _;
use std::net::Ipv4Addr;
use std::time::Duration;

use barras_testkit::{RecordedStream, SeedFolder, TestAuthority, closed_port};
use prometheus::Registry;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::Instant;
use url::Url;

use super::attempts;
use crate::{
    BuildError, ProviderError, ProviderMetrics, StreamClient, StreamConnection, StreamMessage,
    StreamSettings,
};

/// Long enough for a loaded machine, and never reached by a test that passes.
const LONG: Duration = Duration::from_secs(20);

/// The folder of the recording of `connections`, written for the test `test`.
fn recording(test: &str, connections: &Value) -> SeedFolder {
    let recording = json!({ "origin": "Written by this test.", "connections": connections });
    SeedFolder::new(temp_dir(), test).with("recording.json", recording.to_string())
}

/// The stream of one connection that takes `steps`, then ends as `end` says.
async fn playing(test: &str, steps: Value, end: &str) -> RecordedStream {
    let folder = recording(test, &json!([{ "steps": steps, "end": end }]));
    RecordedStream::start(folder.path().join("recording.json")).await
}

fn client(settings: StreamSettings, registry: &Registry) -> StreamClient {
    let metrics = ProviderMetrics::register(registry).unwrap();
    StreamClient::new("sample", settings, &metrics).unwrap()
}

async fn connect_to(
    stream: &RecordedStream,
    settings: StreamSettings,
    registry: &Registry,
) -> StreamConnection {
    client(settings, registry)
        .connect(&Url::parse(stream.url()).unwrap())
        .await
        .unwrap()
}

/// The error and its sources, one sentence after another, as a log would write them.
fn chain(error: &ProviderError) -> String {
    match error.source() {
        Some(cause) => format!("{error}: {cause}"),
        None => error.to_string(),
    }
}

fn text(text: &str) -> StreamMessage {
    StreamMessage::Text(text.to_owned())
}

/// The URL of a server that takes one connection, reads its request's head and answers `answer`.
async fn answering(answer: &'static str) -> Url {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = Url::parse(&format!("ws://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(socket.read_u8().await.unwrap());
        }
        socket.write_all(answer.as_bytes()).await.unwrap();
    });
    url
}

#[tokio::test]
async fn sends_texts_and_brings_the_source_s_until_it_closes() {
    let stream = playing(
        "stream-texts",
        json!([
            { "expect": { "event": "subscribe" } },
            { "send": "one" },
            { "sendInFrames": ["tw", "o"] },
        ]),
        "close",
    )
    .await;
    let registry = Registry::new();
    let mut connection = connect_to(&stream, StreamSettings::default(), &registry).await;

    connection.send(r#"{"event":"subscribe"}"#).await.unwrap();

    assert_eq!(connection.next().await.unwrap(), text("one"));
    assert_eq!(connection.next().await.unwrap(), text("two"));
    assert_eq!(connection.next().await.unwrap(), StreamMessage::Closed);
    // Nothing comes after a close, and nothing can be sent.
    assert_eq!(connection.next().await.unwrap(), StreamMessage::Closed);
    let error = connection.send("late").await.unwrap_err();
    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    // One connection, however many texts it carried and however it ended.
    assert_eq!(attempts(&registry, "sample"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_text_past_what_it_keeps_for_writing_is_refused_and_not_kept() {
    let stream = playing("stream-write-buffer", json!([{ "expect": {} }]), "close").await;
    let mut connection = connect_to(&stream, StreamSettings::default(), &Registry::new()).await;

    let error = connection.send(&"a".repeat(64 * 1024)).await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    // The recording fails the test on any other frame than the next.
    connection.send("{}").await.unwrap();
    assert_eq!(connection.next().await.unwrap(), StreamMessage::Closed);
}

#[tokio::test]
async fn answers_a_ping_and_passes_it_over() {
    // The recording waits for the pong before its text.
    let stream = playing(
        "stream-ping",
        json!([{ "ping": "still there" }, { "send": "after" }]),
        "close",
    )
    .await;
    let mut connection = connect_to(&stream, StreamSettings::default(), &Registry::new()).await;

    assert_eq!(connection.next().await.unwrap(), text("after"));
}

#[tokio::test]
async fn a_binary_message_is_not_what_the_adapter_reads() {
    let stream = playing(
        "stream-binary",
        json!([{ "sendBinary": "s3cr3t" }]),
        "silence",
    )
    .await;
    let registry = Registry::new();
    let mut connection = connect_to(&stream, StreamSettings::default(), &registry).await;

    let error = connection.next().await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(
        chain(&error),
        "the provider answered what the adapter cannot read: a message is not text"
    );
    assert_eq!(attempts(&registry, "sample"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_message_and_a_frame_of_64_kib_are_read_and_a_byte_more_is_refused() {
    let longest = "a".repeat(64 * 1024);
    let half = "a".repeat(32 * 1024);
    let over = format!("{longest}a");
    let over_in_frames = json!([half, half, "a"]);
    for (test, step, read) in [
        ("frame", json!({ "send": longest }), true),
        ("message", json!({ "sendInFrames": [half, half] }), true),
        ("frame-over", json!({ "send": over }), false),
        (
            "message-over",
            json!({ "sendInFrames": over_in_frames }),
            false,
        ),
    ] {
        let stream = playing(&format!("stream-limit-{test}"), json!([step]), "silence").await;
        let mut connection = connect_to(&stream, StreamSettings::default(), &Registry::new()).await;

        let next = connection.next().await;

        if read {
            assert_eq!(next.unwrap(), text(&longest), "{test}");
        } else {
            let error = next.unwrap_err();
            assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE", "{test}");
            assert_eq!(
                chain(&error),
                "the provider answered what the adapter cannot read: a message is longer than \
                 65536 bytes",
                "{test}"
            );
        }
    }
}

#[tokio::test]
async fn a_source_silent_past_the_limit_did_not_answer_in_time() {
    let stream = playing("stream-silence", json!([{ "send": "one" }]), "silence").await;
    let registry = Registry::new();
    let silence = Duration::from_millis(100);
    let settings = StreamSettings {
        silence,
        ..StreamSettings::default()
    };
    let mut connection = connect_to(&stream, settings, &registry).await;
    assert_eq!(connection.next().await.unwrap(), text("one"));
    let last_frame = Instant::now();

    // Each call dropped before its answer: the silence counts from the last frame, not from a call.
    let error = loop {
        let next = tokio::time::timeout(Duration::from_millis(20), connection.next()).await;
        if let Ok(next) = next {
            break next.unwrap_err();
        }
        assert!(last_frame.elapsed() < LONG, "the silence never ended it");
    };

    assert_eq!(error.code(), "PROVIDER_TIMEOUT");
    assert_eq!(
        chain(&error),
        "the provider did not answer in time: no frame within 100ms"
    );
    assert_eq!(attempts(&registry, "sample"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_ping_ends_a_silence() {
    // Each ping comes before the limit, and the text long after it.
    let silence = Duration::from_millis(400);
    let settings = StreamSettings {
        silence,
        ..StreamSettings::default()
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = Url::parse(&format!("ws://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;

        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
        for _ in 0..8 {
            socket.send(Message::Ping("p".into())).await.unwrap();
            tokio::time::sleep(silence / 4).await;
        }
        socket.send(Message::text("after")).await.unwrap();
    });
    let mut connection = client(settings, &Registry::new())
        .connect(&url)
        .await
        .unwrap();

    assert_eq!(connection.next().await.unwrap(), text("after"));
}

#[tokio::test]
async fn a_source_that_drops_the_connection_is_unavailable() {
    let stream = playing("stream-drop", json!([{ "send": "one" }]), "drop").await;
    let registry = Registry::new();
    let mut connection = connect_to(&stream, StreamSettings::default(), &registry).await;
    assert_eq!(connection.next().await.unwrap(), text("one"));

    let error = connection.next().await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    assert_eq!(attempts(&registry, "sample"), ["succeeded 1"]);
}

#[tokio::test]
async fn only_wss_or_ws_on_a_loopback_host_is_opened() {
    let registry = Registry::new();
    let client = client(StreamSettings::default(), &registry);
    for url in [
        "ws://ws.bitstamp.net/s3cr3t",
        "http://127.0.0.1:9/",
        "https://ws.bitstamp.net/",
    ] {
        let error = client.connect(&Url::parse(url).unwrap()).await.unwrap_err();

        assert_eq!(error.code(), "PROVIDER_INSECURE_ORIGIN", "{url}");
        assert!(!chain(&error).contains("s3cr3t"));
    }
    // Refused before an attempt.
    assert!(attempts(&registry, "sample").is_empty());
}

#[tokio::test]
async fn a_source_that_takes_no_connection_is_unavailable() {
    let registry = Registry::new();
    let url = Url::parse(&format!("ws://127.0.0.1:{}/", closed_port())).unwrap();

    let error = client(StreamSettings::default(), &registry)
        .connect(&url)
        .await
        .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    assert_eq!(attempts(&registry, "sample"), ["unavailable 1"]);
}

#[tokio::test]
async fn an_upgrade_refused_is_its_status_and_counts_once() {
    for (answer, code, counted) in [
        (
            "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n",
            "PROVIDER_UNAVAILABLE",
            "unavailable 1",
        ),
        (
            "HTTP/1.1 429 Too Many Requests\r\nretry-after: 7\r\ncontent-length: 0\r\n\r\n",
            "PROVIDER_RATE_LIMITED",
            "rate_limited 1",
        ),
        (
            "HTTP/1.1 403 s3cr3t\r\ncontent-length: 0\r\n\r\n",
            "PROVIDER_REJECTED",
            "rejected 1",
        ),
        (
            "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n",
            "PROVIDER_UNEXPECTED_RESPONSE",
            "unexpected_response 1",
        ),
        (
            "s3cr3t\r\n\r\n",
            "PROVIDER_UNEXPECTED_RESPONSE",
            "unexpected_response 1",
        ),
        ("", "PROVIDER_UNAVAILABLE", "unavailable 1"),
    ] {
        let registry = Registry::new();
        let url = answering(answer).await;

        let error = client(StreamSettings::default(), &registry)
            .connect(&url)
            .await
            .unwrap_err();

        assert_eq!(error.code(), code, "{answer}");
        assert_eq!(attempts(&registry, "sample"), [counted], "{answer}");
        assert!(!chain(&error).contains("s3cr3t"), "{answer}");
    }
}

#[tokio::test]
async fn a_handshake_past_its_limit_did_not_answer_in_time() {
    // A server that takes the connection and never answers the upgrade.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = Url::parse(&format!("ws://{}/", listener.local_addr().unwrap())).unwrap();
    let registry = Registry::new();
    let settings = StreamSettings {
        handshake_timeout: Duration::from_millis(50),
        ..StreamSettings::default()
    };

    let error = client(settings, &registry).connect(&url).await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_TIMEOUT");
    assert_eq!(attempts(&registry, "sample"), ["timeout 1"]);
}

#[tokio::test]
async fn joins_a_source_that_speaks_tls_1_2_alone() {
    let authority = TestAuthority::new(temp_dir());
    let folder = recording(
        "stream-tls",
        &json!([{ "steps": [{ "expect": {} }, { "send": "one" }], "end": "close" }]),
    );
    let stream = RecordedStream::start_tls(
        folder.path().join("recording.json"),
        &authority.server_certificate(),
    )
    .await;
    assert!(stream.url().starts_with("wss://"));
    let registry = Registry::new();
    let mut connection = trusting(&authority, &registry)
        .connect(&Url::parse(stream.url()).unwrap())
        .await
        .unwrap();

    connection.send("{}").await.unwrap();

    assert_eq!(connection.next().await.unwrap(), text("one"));
    assert_eq!(attempts(&registry, "sample"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_certificate_of_another_host_or_of_another_authority_is_refused() {
    let authority = TestAuthority::new(temp_dir());
    let another = TestAuthority::new(temp_dir());
    for certificate in [
        authority.server_certificate_for("db.example"),
        another.server_certificate(),
    ] {
        let folder = recording("stream-certificate", &json!([]));
        let stream =
            RecordedStream::start_tls(folder.path().join("recording.json"), &certificate).await;
        let registry = Registry::new();

        let error = trusting(&authority, &registry)
            .connect(&Url::parse(stream.url()).unwrap())
            .await
            .unwrap_err();

        assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
        assert_eq!(attempts(&registry, "sample"), ["unavailable 1"]);
    }
}

#[tokio::test]
async fn the_operating_system_s_roots_refuse_a_test_s_own_authority() {
    let authority = TestAuthority::new(temp_dir());
    let folder = recording("stream-system-roots", &json!([]));
    let stream = RecordedStream::start_tls(
        folder.path().join("recording.json"),
        &authority.server_certificate(),
    )
    .await;

    let error = client(StreamSettings::default(), &Registry::new())
        .connect(&Url::parse(stream.url()).unwrap())
        .await
        .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
}

/// A client that trusts `authority` alone.
fn trusting(authority: &TestAuthority, registry: &Registry) -> StreamClient {
    let metrics = ProviderMetrics::register(registry).unwrap();
    StreamClient::trusting(
        authority.root_path(),
        "sample",
        StreamSettings::default(),
        &metrics,
    )
    .unwrap()
}

#[test]
fn a_provider_s_name_must_be_snake_case() {
    let metrics = ProviderMetrics::register(&Registry::new()).unwrap();

    let built = StreamClient::new("Sample", StreamSettings::default(), &metrics);

    assert!(matches!(
        built,
        Err(BuildError::NotSnakeCase { provider: "Sample" })
    ));
}

#[test]
fn the_defaults_are_those_of_adr_0048() {
    assert_eq!(
        StreamSettings::default(),
        StreamSettings {
            connect_timeout: Duration::from_secs(2),
            handshake_timeout: Duration::from_secs(10),
            silence: Duration::from_secs(30),
            max_message_bytes: 65_536,
        }
    );
}

#[tokio::test]
async fn its_debug_names_the_host_alone() {
    let stream = playing("stream-debug", json!([]), "silence").await;
    let mut url = Url::parse(stream.url()).unwrap();
    url.set_path("/s3cr3t");
    url.set_query(Some("token=s3cr3t"));
    let client = client(StreamSettings::default(), &Registry::new());

    let connection = client.connect(&url).await.unwrap();

    assert_eq!(
        format!("{connection:?}"),
        r#"StreamConnection { host: "127.0.0.1", .. }"#
    );
    assert!(format!("{client:?}").starts_with(r#"StreamClient { provider: "sample", "#));
}
