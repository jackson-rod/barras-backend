//! The template's stream (ADR-0048; BAR-34 plan S9): a websocket to a source, opened over the
//! template's TLS, with its limits and its metrics.

use std::fmt;
#[cfg(any(test, feature = "testing"))]
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures_util::{SinkExt, StreamExt};
use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout, timeout_at};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::error::{CapacityError, ProtocolError};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error as SocketError, Message};
use tokio_tungstenite::{WebSocketStream, client_async_with_config};
use url::{Host, Url};

use crate::client::{is_allowed_stream, is_snake_case, tls_configuration};
use crate::error::{Cause, Kind, error_of_status};
use crate::metrics::Series;
use crate::{BuildError, ProviderError, ProviderMetrics};

/// The settings of a provider's stream. The defaults suit most sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSettings {
    /// How long the TCP connection may take to open: 2 seconds by default.
    pub connect_timeout: Duration,
    /// How long the TLS handshake and the upgrade may take together: 10 seconds by default.
    pub handshake_timeout: Duration,
    /// How long the stream may go without a frame of the source, a ping included, and how long a
    /// text may take to be sent: 30 seconds by default.
    pub silence: Duration,
    /// The longest message read, and the longest frame of one, in bytes: 64 KiB by default.
    pub max_message_bytes: usize,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(2),
            handshake_timeout: Duration::from_secs(10),
            silence: Duration::from_secs(30),
            max_message_bytes: 64 * 1024,
        }
    }
}

/// The most a connection keeps for writing while its source reads nothing. tungstenite's default is no
/// limit, and a source that pings without reading would have it queue a pong for each: past this,
/// only the latest pong waits. What a provider sends is far shorter.
const MOST_WRITE_BUFFER: usize = 64 * 1024;

/// The websocket client of one provider, built from the template:
///
/// - over the TLS of every client, rustls on `ring` with the operating system's root certificates,
///   which prefers 1.3 and joins a source that speaks 1.2 alone;
/// - only `wss` URLs, or `ws` ones on a loopback host, as a recorded stream's: any other is refused
///   before a connection;
/// - the limits of its [`StreamSettings`];
/// - each connection counted once in the provider's metrics, with its outcome and its time to the
///   upgrade.
///
/// It opens each connection once: connecting again, and when, is its caller's.
pub struct StreamClient {
    provider: &'static str,
    tls: TlsConnector,
    settings: StreamSettings,
    series: Series,
}

impl StreamClient {
    /// The stream client of the provider named `provider`, which labels its metrics: so snake_case
    /// and stable. Its series are made now, at zero.
    pub fn new(
        provider: &'static str,
        settings: StreamSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        Self::over(provider, tls_configuration(), settings, metrics)
    }

    /// The same client, which trusts the certificate authority whose certificate is at `root`, in
    /// PEM, in place of the operating system's: a test's own.
    #[cfg(any(test, feature = "testing"))]
    pub fn trusting(
        root: &Path,
        provider: &'static str,
        settings: StreamSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        use rustls::pki_types::CertificateDer;
        use rustls::pki_types::pem::PemObject;

        let mut roots = rustls::RootCertStore::empty();
        let certificate =
            CertificateDer::from_pem_file(root).map_err(|error| BuildError::Client {
                provider,
                source: error.into(),
            })?;
        let tls = roots
            .add(certificate)
            .and_then(|()| crate::client::tls_configuration_trusting(roots));
        Self::over(provider, tls, settings, metrics)
    }

    fn over(
        provider: &'static str,
        tls: Result<ClientConfig, rustls::Error>,
        settings: StreamSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        if !is_snake_case(provider) {
            return Err(BuildError::NotSnakeCase { provider });
        }
        let tls = tls.map_err(|error| BuildError::Client {
            provider,
            source: error.into(),
        })?;
        let series = metrics.of(provider).map_err(|error| BuildError::Client {
            provider,
            source: error.into(),
        })?;
        Ok(Self {
            provider,
            tls: TlsConnector::from(Arc::new(tls)),
            settings,
            series,
        })
    }

    /// Opens a connection to `url`: TCP, TLS for a `wss` URL, and the upgrade. A URL that is not
    /// `wss`, nor `ws` on a loopback host, is refused before any attempt.
    pub async fn connect(&self, url: &Url) -> Result<StreamConnection, ProviderError> {
        if !is_allowed_stream(url) {
            return Err(ProviderError::InsecureOrigin);
        }
        self.series.time(self.open(url)).await
    }

    async fn open(&self, url: &Url) -> Result<StreamConnection, ProviderError> {
        let host = host_of(url);
        let port = url.port_or_known_default().unwrap_or_default();
        let limit = self.settings.connect_timeout;
        let tcp = timeout(limit, TcpStream::connect((host.as_str(), port)))
            .await
            .map_err(|_| ProviderError::Timeout(Cause::new(Kind::NoConnectionWithin(limit))))?
            .map_err(|_| not_connected())?;
        // Without Nagle's delay, so that each text leaves at once. A socket that refuses it still
        // works.
        let _ = tcp.set_nodelay(true);
        let limit = self.settings.handshake_timeout;
        let socket = timeout(limit, self.upgrade(url, &host, tcp))
            .await
            .map_err(|_| ProviderError::Timeout(Cause::new(Kind::NoAnswerWithin(limit))))??;
        Ok(StreamConnection {
            host,
            socket,
            settings: self.settings,
            last_frame: Instant::now(),
        })
    }

    async fn upgrade(
        &self,
        url: &Url,
        host: &str,
        tcp: TcpStream,
    ) -> Result<Socket, ProviderError> {
        let transport: Box<dyn Transport> = if url.scheme() == "wss" {
            let name = ServerName::try_from(host.to_owned()).map_err(|_| not_connected())?;
            let tls = self.tls.connect(name, tcp).await;
            Box::new(tls.map_err(|_| not_connected())?)
        } else {
            Box::new(tcp)
        };
        let limit = self.settings.max_message_bytes;
        let config = WebSocketConfig::default()
            .max_message_size(Some(limit))
            .max_frame_size(Some(limit))
            // Nothing is held back: each text leaves as it is sent.
            .write_buffer_size(0)
            .max_write_buffer_size(MOST_WRITE_BUFFER);
        let (socket, _) = client_async_with_config(url.as_str(), transport, Some(config))
            .await
            .map_err(|error| failure(error, limit))?;
        Ok(socket)
    }
}

impl fmt::Debug for StreamClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamClient")
            .field("provider", &self.provider)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

/// What the socket is opened over: TCP, or TLS over it.
trait Transport: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> Transport for T {}

type Socket = WebSocketStream<Box<dyn Transport>>;

/// What a stream brings next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamMessage {
    /// A text message, whole.
    Text(String),
    /// The source closed the connection, which brings nothing more.
    Closed,
}

/// An open connection to a source's stream. A failure ends it: its caller drops it.
pub struct StreamConnection {
    host: String,
    socket: Socket,
    settings: StreamSettings,
    /// When the source's last frame came: kept here, so that a [`next`](Self::next) dropped before
    /// its answer does not start the silence over.
    last_frame: Instant,
}

impl StreamConnection {
    /// Sends `text` in one text frame.
    pub async fn send(&mut self, text: &str) -> Result<(), ProviderError> {
        let StreamSettings {
            silence,
            max_message_bytes,
            ..
        } = self.settings;
        timeout(silence, self.socket.send(Message::text(text)))
            .await
            .map_err(|_| ProviderError::Timeout(Cause::new(Kind::NoAnswerWithin(silence))))?
            .map_err(|error| failure(error, max_message_bytes))
    }

    /// The source's next text, or its close. A ping is answered and passed over. A binary message,
    /// and a message or a frame over the limit, are `PROVIDER_UNEXPECTED_RESPONSE`; no frame within
    /// the silence allowed is `PROVIDER_TIMEOUT`; a connection lost without a close is
    /// `PROVIDER_UNAVAILABLE`. A call dropped before its answer loses nothing.
    pub async fn next(&mut self) -> Result<StreamMessage, ProviderError> {
        let StreamSettings {
            silence,
            max_message_bytes,
            ..
        } = self.settings;
        loop {
            let message = timeout_at(self.last_frame + silence, self.socket.next())
                .await
                .map_err(|_| ProviderError::Timeout(Cause::new(Kind::SilentFor(silence))))?;
            self.last_frame = Instant::now();
            match message {
                Some(Ok(Message::Text(text))) => {
                    return Ok(StreamMessage::Text(text.as_str().to_owned()));
                }
                // tungstenite has queued the pong, and sends it on the next read.
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Binary(_) | Message::Frame(_))) => {
                    return Err(ProviderError::UnexpectedResponse(Cause::new(Kind::NotText)));
                }
                Some(Ok(Message::Close(_))) => {
                    // The answer to the close, which tungstenite has queued. The source is leaving:
                    // whether it reads it changes nothing.
                    let _ = timeout(self.settings.connect_timeout, self.socket.flush()).await;
                    return Ok(StreamMessage::Closed);
                }
                None => return Ok(StreamMessage::Closed),
                Some(Err(error)) => return Err(failure(error, max_message_bytes)),
            }
        }
    }
}

/// Names the source's host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for StreamConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamConnection")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

/// The host of `url`, as a connection and a certificate name it: an IPv6 address without its
/// brackets.
fn host_of(url: &Url) -> String {
    match url.host() {
        Some(Host::Domain(name)) => name.to_owned(),
        Some(Host::Ipv4(address)) => address.to_string(),
        Some(Host::Ipv6(address)) => address.to_string(),
        None => String::new(),
    }
}

fn not_connected() -> ProviderError {
    ProviderError::Unavailable(Cause::new(Kind::ConnectionFailed))
}

/// The error of a websocket that failed, in the adapter's words: tungstenite's own can quote a
/// header or a frame. `limit` is the longest message it reads.
fn failure(error: SocketError, limit: usize) -> ProviderError {
    match error {
        // The upgrade was answered with another status than 101. A `Retry-After` date counts from
        // the wall clock, on which the source wrote it.
        SocketError::Http(answer) => error_of_status(
            answer.status(),
            answer.headers(),
            SystemTime::now(),
        )
        .unwrap_or_else(|| {
            ProviderError::UnexpectedResponse(Cause::new(Kind::Status(answer.status().as_u16())))
        }),
        SocketError::Capacity(CapacityError::MessageTooLong { .. }) => {
            ProviderError::UnexpectedResponse(Cause::new(Kind::MessageTooLong(limit)))
        }
        // The source reads nothing, so what is sent has no place left to wait.
        SocketError::WriteBufferFull(_)
        | SocketError::Io(_)
        | SocketError::ConnectionClosed
        | SocketError::AlreadyClosed
        | SocketError::Protocol(
            ProtocolError::HandshakeIncomplete
            | ProtocolError::ResetWithoutClosingHandshake
            | ProtocolError::SendAfterClosing,
        ) => ProviderError::Unavailable(Cause::new(Kind::ExchangeFailed)),
        _ => ProviderError::UnexpectedResponse(Cause::new(Kind::NotAWebSocket)),
    }
}
