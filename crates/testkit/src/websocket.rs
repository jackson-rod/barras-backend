//! A websocket client for the tests of the realtime gateway, the `e2e_` tests and the load smoke
//! (BAR-5 spec §4.6): one connection to a `ws://` URL, which sends frames as a test writes them
//! and reads the server's, with a deadline on each wait.

use std::fmt;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout_at};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue, Response};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::protocol::frame::coding::{CloseCode, Data, OpCode};
use tokio_tungstenite::tungstenite::protocol::frame::{CloseFrame, Frame};
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// The read buffer of each client. tungstenite allocates its read buffer whole and keeps it, so
/// with its default of 128 KiB the load smoke's 10,000 clients would hold more than a gigabyte
/// (BAR-5 plan, appendix A.5).
const READ_BUFFER: usize = 4 * 1024;

/// One websocket connection of a test. Pings from the server are answered, and never handed to
/// the test, as a browser does. Every wait fails the test when its deadline passes or when
/// something else than what it waits for comes.
pub struct WebSocketClient {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

/// A close frame from the server: its code, and the reason it gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close {
    pub code: u16,
    pub reason: String,
}

/// What came from the server, for a test that cannot tell which will: a JSON text frame, or a
/// close frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Received {
    Json(Value),
    Close(Close),
}

/// Why a connection did not upgrade.
#[derive(Debug)]
pub enum ConnectError {
    /// The server answered the upgrade with another status than 101.
    Refused(Refusal),
    /// The connection could not be made, or the handshake failed: what tungstenite said.
    Failed(String),
}

/// An answer to the upgrade other than 101: its status, its headers, in order, and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Refusal {
    fn of(response: Response<Option<Vec<u8>>>) -> Self {
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
                (name.as_str().to_owned(), value)
            })
            .collect();
        Self {
            status: response.status().as_u16(),
            headers,
            body: response.into_body().unwrap_or_default(),
        }
    }

    /// The value of the header `name`, in any case: the first, when it came more than once.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

impl WebSocketClient {
    /// Opens a connection to `url`, a `ws://` URL; the test fails when it does not upgrade.
    pub async fn connect(url: &str) -> Self {
        match Self::try_connect(url).await {
            Ok(client) => client,
            Err(error) => panic!("the websocket at {url} did not open: {error:?}"),
        }
    }

    /// Opens a connection to `url`, or says why it did not upgrade, the server's answer
    /// included when it refused.
    pub async fn try_connect(url: &str) -> Result<Self, ConnectError> {
        Self::try_connect_with_headers(url, &[]).await
    }

    /// Opens a connection to `url` with `headers` added to the handshake's request, as a proxy
    /// adds `X-Forwarded-For`, or says why it did not upgrade.
    pub async fn try_connect_with_headers(
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Self, ConnectError> {
        let mut request = url
            .into_client_request()
            .map_err(|error| ConnectError::Failed(error.to_string()))?;
        for &(name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|error| ConnectError::Failed(error.to_string()))?;
            let value = HeaderValue::from_str(value)
                .map_err(|error| ConnectError::Failed(error.to_string()))?;
            request.headers_mut().append(name, value);
        }
        let config = WebSocketConfig::default().read_buffer_size(READ_BUFFER);
        // Without Nagle's delay, so that a frame a test sends leaves at once.
        match tokio_tungstenite::connect_async_with_config(request, Some(config), true).await {
            Ok((socket, _)) => Ok(Self { socket }),
            Err(Error::Http(response)) => Err(ConnectError::Refused(Refusal::of(*response))),
            Err(error) => Err(ConnectError::Failed(error.to_string())),
        }
    }

    /// Sends `frame`, written as JSON, in one text frame.
    pub async fn send_json(&mut self, frame: &Value) {
        self.send(Message::text(frame.to_string())).await;
    }

    /// Sends `text` as it is, in one text frame, whatever its length.
    pub async fn send_text(&mut self, text: &str) {
        self.send(Message::text(text)).await;
    }

    /// Sends `bytes` in one binary frame.
    pub async fn send_binary(&mut self, bytes: &[u8]) {
        self.send(Message::binary(bytes.to_vec())).await;
    }

    /// Sends `text` as one text message cut into frames of `frame_len` bytes, the last one
    /// shorter, so that a message over a limit can be made of frames under it. `text` is cut
    /// between bytes: an ASCII text keeps each frame valid on its own.
    pub async fn send_text_in_frames(&mut self, text: &str, frame_len: usize) {
        let pieces: Vec<&[u8]> = text.as_bytes().chunks(frame_len.max(1)).collect();
        let last = pieces.len().saturating_sub(1);
        for (index, piece) in pieces.into_iter().enumerate() {
            let opcode = if index == 0 {
                Data::Text
            } else {
                Data::Continue
            };
            let frame = Frame::message(piece.to_vec(), OpCode::Data(opcode), index == last);
            self.send(Message::Frame(frame)).await;
        }
    }

    /// The next frame from the server, which must be a JSON text frame, within `within`.
    pub async fn next_json(&mut self, within: Duration) -> Value {
        match self.next_message(Instant::now() + within).await {
            Message::Text(text) => json_of(text.as_str()),
            other => panic!("expected a JSON frame, got {}", Described(&other)),
        }
    }

    /// The next frame from the server, which must be a close frame, within `within`. The close
    /// is answered, as a client must, and the connection read to its end within the same
    /// deadline. A close frame without a code reads as 1005, as RFC 6455 §7.1.5 has it.
    pub async fn next_close(&mut self, within: Duration) -> Close {
        let deadline = Instant::now() + within;
        match self.next_message(deadline).await {
            Message::Close(frame) => self.closed(frame, deadline).await,
            other => panic!("expected a close frame, got {}", Described(&other)),
        }
    }

    /// The next frame from the server, a JSON text frame or a close frame, within `within`: for
    /// a test that cannot tell which comes, as when a server may close a socket it cannot take
    /// yet. A close is answered, and the connection read to its end, as
    /// [`next_close`](Self::next_close) does.
    pub async fn next_json_or_close(&mut self, within: Duration) -> Received {
        let deadline = Instant::now() + within;
        match self.next_message(deadline).await {
            Message::Text(text) => Received::Json(json_of(text.as_str())),
            Message::Close(frame) => Received::Close(self.closed(frame, deadline).await),
            other => panic!(
                "expected a JSON or a close frame, got {}",
                Described(&other)
            ),
        }
    }

    /// Answers the server's close, `frame`, and reads the connection to its end, by `deadline`.
    async fn closed(&mut self, frame: Option<CloseFrame>, deadline: Instant) -> Close {
        // tungstenite answers a close on the next read, and the server then ends the connection;
        // an error past the close only says how it ended.
        let _ = timeout_at(deadline, async {
            while let Some(Ok(_)) = self.socket.next().await {}
        })
        .await;
        match frame {
            Some(frame) => Close {
                code: frame.code.into(),
                reason: frame.reason.as_str().to_owned(),
            },
            None => Close {
                code: 1005,
                reason: String::new(),
            },
        }
    }

    /// Closes the connection with a normal close (1000), and waits for the server's answer.
    pub async fn close(mut self) {
        let normal = CloseFrame {
            code: CloseCode::Normal,
            reason: "".into(),
        };
        if let Err(error) = self.socket.close(Some(normal)).await {
            panic!("the close could not be sent: {error}");
        }
        while let Some(Ok(_)) = self.socket.next().await {}
    }

    async fn send(&mut self, message: Message) {
        let described = Described(&message).to_string();
        if let Err(error) = self.socket.send(message).await {
            panic!("{described} could not be sent: {error}");
        }
    }

    /// The next message other than a ping or a pong, by `deadline`.
    async fn next_message(&mut self, deadline: Instant) -> Message {
        let next = async {
            loop {
                match self.socket.next().await {
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    Some(Ok(message)) => return message,
                    Some(Err(error)) => panic!("the connection failed: {error}"),
                    None => panic!("the connection ended without a close frame"),
                }
            }
        };
        match timeout_at(deadline, next).await {
            Ok(message) => message,
            Err(_) => panic!("nothing came within the deadline"),
        }
    }
}

/// `text`, a text frame from the server, read as JSON; the test fails when it is not.
fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|error| {
        panic!("expected a JSON frame, got a text frame that is not JSON ({error}): {text}")
    })
}

/// A message, named by its kind and its size: a large payload stays out of a test's failure.
struct Described<'a>(&'a Message);

impl fmt::Display for Described<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Message::Text(text) => write!(f, "a text frame of {} bytes", text.len()),
            Message::Binary(bytes) => write!(f, "a binary frame of {} bytes", bytes.len()),
            Message::Ping(_) => f.write_str("a ping"),
            Message::Pong(_) => f.write_str("a pong"),
            Message::Close(Some(frame)) => write!(
                f,
                "a close frame ({} {:?})",
                u16::from(frame.code),
                frame.reason.as_str()
            ),
            Message::Close(None) => f.write_str("a close frame without a code"),
            Message::Frame(frame) => write!(f, "a raw frame of {} bytes", frame.len()),
        }
    }
}
