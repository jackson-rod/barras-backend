//! A source's websocket that plays a recording, for the contract tests of the providers.

use std::fs;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::{SinkExt, StreamExt};
use rustls::ServerConfig;
use rustls::crypto::ring;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::version::TLS12;
use serde::Deserialize;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::Frame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::{Data, OpCode};

use crate::ServerCertificate;

/// A source's websocket that plays a recording, for a provider's contract tests (BAR-34 plan S10):
/// a server on a port of `127.0.0.1` that the system picks.
///
/// Each connection of the recording is played to one client, in the recording's order, one after
/// another: a client that connects again gets the next. A frame of the client that the recording
/// does not expect where it comes, and a connection past the last, fail the test when the stream is
/// dropped.
#[derive(Debug)]
pub struct RecordedStream {
    url: String,
    /// What the client did that the recording does not hold: a panic of the server's task would
    /// fail no test.
    unexpected: Unexpected,
    server: JoinHandle<()>,
}

type Unexpected = Arc<Mutex<Vec<String>>>;

impl RecordedStream {
    /// Serves the recording at `recording`, a JSON file, at a `ws://` URL:
    ///
    /// ```json
    /// {
    ///   "origin": "Captured from wss://stream.example.com on 2026-12-22.",
    ///   "connections": [
    ///     {
    ///       "steps": [
    ///         { "expect": { "event": "subscribe", "channel": "trades" } },
    ///         { "send": "{\"event\":\"trade\",\"price\":\"1.50\"}" }
    ///       ],
    ///       "end": "close"
    ///     }
    ///   ]
    /// }
    /// ```
    ///
    /// - `origin` says where the frames come from: the source's URL and the date of the capture, or
    ///   that they were written by hand. A recording without one is refused.
    /// - A connection's steps are taken in order. `expect` waits for a text frame of the client and
    ///   compares it as a JSON value, so its spacing and the order of its members do not count.
    ///   `send` sends a text, as it is written. `sendInFrames` sends one text message cut into the
    ///   frames it lists, `sendBinary` a text's bytes in a binary message, and `ping` a ping, whose
    ///   pong it waits for.
    /// - Then the connection ends: `close` sends a close frame, `silence` sends nothing more and
    ///   keeps the connection open until the client leaves, and `drop` drops the socket with no
    ///   close frame.
    ///
    /// Panics when the recording cannot be read.
    pub async fn start(recording: impl AsRef<Path>) -> Self {
        Self::serve(recording.as_ref(), None).await
    }

    /// Serves the recording as [`start`](Self::start) does, at a `wss://` URL: over TLS 1.2 alone,
    /// with `certificate`. A connection whose TLS handshake the client gives up plays nothing.
    pub async fn start_tls(recording: impl AsRef<Path>, certificate: &ServerCertificate) -> Self {
        Self::serve(recording.as_ref(), Some(acceptor(certificate))).await
    }

    async fn serve(path: &Path, tls: Option<TlsAcceptor>) -> Self {
        let text = fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let recording: Recording = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        assert!(
            !recording.origin.trim().is_empty(),
            "the recording {} holds no origin: say where its frames come from",
            path.display()
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap_or_else(|error| panic!("cannot find a free port of 127.0.0.1: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("the recorded stream has no address: {error}"));
        let scheme = if tls.is_some() { "wss" } else { "ws" };
        let unexpected = Unexpected::default();
        let server = tokio::spawn(play(
            listener,
            tls,
            recording.connections,
            Arc::clone(&unexpected),
        ));
        Self {
            url: format!("{scheme}://{address}"),
            unexpected,
            server,
        }
    }

    /// The stream's URL, as `ws://127.0.0.1:<port>`.
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for RecordedStream {
    fn drop(&mut self) {
        self.server.abort();
        let unexpected = self
            .unexpected
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // A second panic while a failed test unwinds would abort the whole test binary.
        if !std::thread::panicking() {
            assert!(
                unexpected.is_empty(),
                "the recorded stream did not expect: {}",
                unexpected.join("; ")
            );
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Recording {
    origin: String,
    connections: Vec<Connection>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Connection {
    steps: Vec<Step>,
    end: End,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Step {
    Expect(Value),
    Send(String),
    SendInFrames(Vec<String>),
    SendBinary(String),
    Ping(String),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum End {
    Close,
    Silence,
    Drop,
}

/// Serves TLS 1.2 alone, with `certificate`.
fn acceptor(certificate: &ServerCertificate) -> TlsAcceptor {
    let chain = CertificateDer::from_pem_slice(certificate.certificate_pem().as_bytes())
        .unwrap_or_else(|error| panic!("cannot read the server's certificate: {error}"));
    let key = PrivateKeyDer::from_pem_slice(certificate.key_pem().as_bytes())
        .unwrap_or_else(|error| panic!("cannot read the server's key: {error}"));
    let configuration = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_protocol_versions(&[&TLS12])
        .and_then(|builder| {
            builder
                .with_no_client_auth()
                .with_single_cert(vec![chain], key)
        })
        .unwrap_or_else(|error| panic!("cannot serve TLS with the certificate: {error}"));
    TlsAcceptor::from(Arc::new(configuration))
}

/// Plays each of `connections` to the next client that connects, and records what a client does
/// that the recording does not hold.
async fn play(
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    connections: Vec<Connection>,
    unexpected: Unexpected,
) {
    let mut connections = connections.into_iter();
    while let Ok((socket, _)) = listener.accept().await {
        // Without Nagle's delay, so that each frame leaves at once.
        let _ = socket.set_nodelay(true);
        match &tls {
            None => play_next(socket, &mut connections, &unexpected).await,
            Some(acceptor) => {
                // A client that refused the certificate, or left, is no connection of the
                // recording.
                if let Ok(socket) = acceptor.accept(socket).await {
                    play_next(socket, &mut connections, &unexpected).await;
                }
            }
        }
    }
}

/// Upgrades `socket` and plays the next of `connections` to it.
async fn play_next<S: AsyncRead + AsyncWrite + Unpin>(
    socket: S,
    connections: &mut impl Iterator<Item = Connection>,
    unexpected: &Unexpected,
) {
    let Ok(mut socket) = tokio_tungstenite::accept_async(socket).await else {
        return record(unexpected, "a connection that is no websocket".to_owned());
    };
    let played = match connections.next() {
        Some(connection) => play_connection(connection, &mut socket).await,
        None => Err("a connection past the last it holds".to_owned()),
    };
    // Recorded before the socket drops, so that a client that saw its end finds it recorded.
    if let Err(what) = played {
        record(unexpected, what);
    }
}

fn record(unexpected: &Unexpected, what: String) {
    unexpected
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(what);
}

/// Plays `connection` on `socket`, or says what the client did that the recording does not hold.
async fn play_connection<S: AsyncRead + AsyncWrite + Unpin>(
    connection: Connection,
    socket: &mut WebSocketStream<S>,
) -> Result<(), String> {
    for step in connection.steps {
        if !take(step, socket).await? {
            // The client left: its test says whether it should have.
            return Ok(());
        }
    }
    match connection.end {
        End::Drop => return Ok(()),
        End::Silence => {}
        End::Close => {
            let _ = socket.close(None).await;
        }
    }
    match next_frame(socket).await {
        Some(frame) => Err(format!("{frame:?}, past the last step")),
        None => Ok(()),
    }
}

/// Takes one step; false when the client has left.
async fn take<S: AsyncRead + AsyncWrite + Unpin>(
    step: Step,
    socket: &mut WebSocketStream<S>,
) -> Result<bool, String> {
    let message = match step {
        Step::Expect(expected) => {
            return match next_frame(socket).await {
                None => Ok(false),
                Some(Message::Text(text))
                    if serde_json::from_str::<Value>(&text).is_ok_and(|sent| sent == expected) =>
                {
                    Ok(true)
                }
                Some(other) => Err(format!("{other:?}, where it expects {expected}")),
            };
        }
        Step::Ping(payload) => {
            if socket
                .send(Message::Ping(payload.clone().into()))
                .await
                .is_err()
            {
                return Ok(false);
            }
            return match next_frame(socket).await {
                None => Ok(false),
                Some(Message::Pong(answer)) if answer == payload.as_bytes() => Ok(true),
                Some(other) => Err(format!("{other:?}, where it expects a pong")),
            };
        }
        Step::SendInFrames(pieces) => return Ok(send_in_frames(pieces, socket).await),
        Step::Send(text) => Message::text(text),
        Step::SendBinary(text) => Message::binary(text.into_bytes()),
    };
    Ok(socket.send(message).await.is_ok())
}

/// Sends one text message, a frame for each of `pieces`; false when the client has left.
async fn send_in_frames<S: AsyncRead + AsyncWrite + Unpin>(
    pieces: Vec<String>,
    socket: &mut WebSocketStream<S>,
) -> bool {
    let last = pieces.len().saturating_sub(1);
    for (index, piece) in pieces.into_iter().enumerate() {
        let kind = if index == 0 {
            Data::Text
        } else {
            Data::Continue
        };
        let frame = Frame::message(piece.into_bytes(), OpCode::Data(kind), index == last);
        if socket.send(Message::Frame(frame)).await.is_err() {
            return false;
        }
    }
    true
}

/// The client's next frame, its close aside; none once it has left.
async fn next_frame<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
) -> Option<Message> {
    while let Some(Ok(message)) = socket.next().await {
        if !message.is_close() {
            return Some(message);
        }
    }
    None
}
