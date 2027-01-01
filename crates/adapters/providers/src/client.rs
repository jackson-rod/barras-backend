//! The template's HTTP client (BAR-6 spec §4.3): one per provider, with its timeouts, its
//! attempts, its metrics and its limit on a body.

use std::error::Error as StdError;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode, redirect};
use rustls::crypto::ring;
use rustls::{ClientConfig, ConfigBuilder, WantsVerifier};
use rustls_platform_verifier::BuilderVerifierExt;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::error::Category;
use thiserror::Error;
use tokio::time::{Instant, timeout_at};
use url::{Host, Url};

use crate::bearer::{BearerToken, NotABearerToken};
use crate::error::{Cause, Kind, ProviderError, error_of_status};
use crate::metrics::{ProviderMetrics, Series};
use crate::pace::Pace;
use crate::retry::{ATTEMPTS, Attempts, LONGEST_RETRY_AFTER, RandomJitter, Retry, retrying};

/// What a provider's client sends as its user agent: the binary that runs it and the binary's
/// version, as in `barras-ingest/0.1.0`, naming no person and no company contact (BAR-6 spec
/// §4.3). Each binary gives its own (BAR-14 spec §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAgent(String);

impl UserAgent {
    /// The user agent `<binary>/<version>`. Each part is an HTTP token (RFC 9110 §5.6.2), so that
    /// the header names one product and nothing else: a space, a `/` or a line break in either is
    /// refused.
    pub fn new(binary: &str, version: &str) -> Result<Self, NotAUserAgent> {
        if is_token(binary) && is_token(version) {
            Ok(Self(format!("{binary}/{version}")))
        } else {
            Err(NotAUserAgent)
        }
    }
}

/// A user agent's binary or version that is not an HTTP token.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("a user agent's binary and version must each be an HTTP token")]
pub struct NotAUserAgent;

/// The settings of a provider's client. The defaults suit most sources; a provider may set its
/// own, as in `ClientSettings { request_timeout: Duration::from_secs(30), ..Default::default() }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientSettings {
    /// How long a connection may take to open, its TLS handshake included: 2 seconds by default.
    pub connect_timeout: Duration,
    /// How long one attempt may take, from the start of its connection to the last byte of its
    /// body: 10 seconds by default.
    pub request_timeout: Duration,
    /// The longest body read, in bytes: 8 MiB by default. A longer one is an answer the adapter
    /// cannot read, so that no source can fill the memory.
    pub max_body_bytes: usize,
    /// How many attempts a request gets at most, the first included: 3 by default.
    pub attempts: u32,
    /// The longest `Retry-After` waited for: 30 seconds by default. A longer one goes back to the
    /// caller at once.
    pub longest_retry_after: Duration,
}

impl Default for ClientSettings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(10),
            max_body_bytes: 8 * 1024 * 1024,
            attempts: ATTEMPTS,
            longest_retry_after: LONGEST_RETRY_AFTER,
        }
    }
}

impl ClientSettings {
    /// These settings with a body of at most `bytes`, or less when they say so already: the cap of a
    /// provider that knows how long its source's answer can be.
    pub(crate) fn reading_at_most(self, bytes: usize) -> Self {
        Self {
            max_body_bytes: self.max_body_bytes.min(bytes),
            ..self
        }
    }
}

/// The HTTP client of one provider, built from the template:
///
/// - HTTP/1.1 over rustls, on `ring`, with the operating system's root certificates;
/// - the timeouts of its [`ClientSettings`];
/// - the [`UserAgent`] of the binary that runs it, as `barras-ingest/<version>`;
/// - only `https` URLs, or `http` ones on a loopback host, as a recorded source's: any other is
///   refused before a request, since plain HTTP would carry the request, a key in its query
///   included, in the clear;
/// - no proxy, since a proxy would come from the environment, which only `barras-bootstrap` reads;
/// - no redirect followed, so that a request goes only where its provider sends it, and a redirect
///   is an answer the adapter cannot read;
/// - a GET, idempotent, made again after a timeout, a connection error, a 5xx or a 429, at most
///   three attempts in all; a POST of JSON made again only when the provider cannot have taken it:
///   no connection, a 5xx or a 429, never an answer that did not come in time or an exchange that
///   broke off once sent;
/// - each attempt counted and timed in the provider's metrics.
#[derive(Debug)]
pub struct ProviderClient {
    provider: &'static str,
    http: Client,
    settings: ClientSettings,
    series: Series,
    pace: Option<Pace>,
    accept: HeaderValue,
}

impl ProviderClient {
    /// The client of the provider named `provider`, which labels its metrics: so snake_case and
    /// stable. Its series are made now, at zero.
    pub fn new(
        provider: &'static str,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        if !is_snake_case(provider) {
            return Err(BuildError::NotSnakeCase { provider });
        }
        let failed =
            |source: Box<dyn StdError + Send + Sync>| BuildError::Client { provider, source };
        let series = metrics.of(provider).map_err(|error| failed(error.into()))?;
        let tls = tls_configuration().map_err(|error| failed(error.into()))?;
        let http = Client::builder()
            .tls_backend_preconfigured(tls)
            .http1_only()
            .connect_timeout(settings.connect_timeout)
            .timeout(settings.request_timeout)
            .user_agent(user_agent.0.as_str())
            .no_proxy()
            .redirect(redirect::Policy::none())
            .build()
            .map_err(|error| failed(error.into()))?;
        Ok(Self {
            provider,
            http,
            settings,
            series,
            pace: None,
            accept: HeaderValue::from_static("*/*"),
        })
    }

    /// The same client, whose every attempt waits for its turn of `pace` first: a request made
    /// again counts against its source's limit as any other does.
    pub(crate) fn paced(mut self, pace: Pace) -> Self {
        self.pace = Some(pace);
        self
    }

    /// The same client, whose every GET asks for JSON, for a source that chooses its layout by the
    /// `Accept` header; any other asks for whatever the source has.
    pub(crate) fn accepting_json(mut self) -> Self {
        self.accept = HeaderValue::from_static("application/json");
        self
    }

    /// The attempts a request of this client gets under `policy`.
    fn attempts(&self, policy: Retry) -> Attempts {
        Attempts::at_most(self.settings.attempts, policy)
            .waiting_at_most(self.settings.longest_retry_after)
    }

    /// Gets `url` and reads its body as a JSON document of the type `T`, making the attempts the
    /// template allows. A URL that is not `https`, nor `http` on a loopback host, is refused
    /// before any attempt.
    pub async fn get_json<T: DeserializeOwned>(&self, url: &Url) -> Result<T, ProviderError> {
        self.get(url, json::<T>).await
    }

    /// Gets `url` and reads its body with `decode`, making the attempts the template allows. A
    /// body `decode` refuses counts as an unexpected response, inside the attempt, as one
    /// `get_json` cannot read does. A URL that is not `https`, nor `http` on a loopback host, is
    /// refused before any attempt.
    pub(crate) async fn get<T>(
        &self,
        url: &Url,
        decode: impl Fn(&[u8]) -> Result<T, Cause>,
    ) -> Result<T, ProviderError> {
        if !is_allowed_origin(url) {
            return Err(ProviderError::InsecureOrigin);
        }
        let attempts = self.attempts(Retry::Always);
        retrying(self.provider, &RandomJitter, attempts, || {
            let request = self.http.get(url.clone());
            self.attempt(request.header(ACCEPT, self.accept.clone()), &decode)
        })
        .await
    }

    /// Posts `body` as JSON to `url`, with `bearer` as its `Authorization`, and reads the answer as
    /// a JSON document of the type `T` (BAR-31 plan S5). The body is written once, before the
    /// first attempt, and every attempt sends the same bytes. A POST may act twice, so another
    /// attempt follows only a failure after which the provider cannot have taken it: no
    /// connection, a 5xx or a 429. A URL that is not `https`, nor `http` on a loopback host, and a
    /// body that cannot be written as JSON, are refused before any attempt.
    pub async fn post_json<T: DeserializeOwned>(
        &self,
        url: &Url,
        bearer: &BearerToken,
        body: &impl Serialize,
    ) -> Result<T, ProviderError> {
        self.post(url, bearer, body, json::<T>).await
    }

    /// Posts as `post_json` does, and reads the answer with `decode`: a body `decode` refuses
    /// counts as an unexpected response, inside the attempt, as one `post_json` cannot read does.
    pub(crate) async fn post<T>(
        &self,
        url: &Url,
        bearer: &BearerToken,
        body: &impl Serialize,
        decode: impl Fn(&[u8]) -> Result<T, Cause>,
    ) -> Result<T, ProviderError> {
        if !is_allowed_origin(url) {
            return Err(ProviderError::InsecureOrigin);
        }
        let body = serde_json::to_vec(body)
            .map_err(|_| ProviderError::UnexpectedResponse(Cause::new(Kind::BodyNotJson)))?;
        let json_type = HeaderValue::from_static("application/json");
        let attempts = self.attempts(Retry::UnlessSent);
        retrying(self.provider, &RandomJitter, attempts, || {
            let request = self
                .http
                .post(url.clone())
                .header(AUTHORIZATION, bearer.header().clone())
                .header(CONTENT_TYPE, json_type.clone())
                .header(ACCEPT, json_type.clone())
                .body(body.clone());
            self.attempt(request, &decode)
        })
        .await
    }

    /// Gets, or deletes, `url` with `call`'s token, by its deadline, and reads the answer with
    /// `decode`; `None` when it is a 404 whose body `call.is_missing` accepts, the source's own
    /// word that it does not have the thing, which counts as a success. Any other 404, such as a
    /// wrong base URL's, is refused. Both methods are idempotent, so both are made again by a GET's
    /// rule; the attempts, the waits between them and the wait for a turn all end at the deadline,
    /// and an attempt it cuts counts as a timeout.
    pub(crate) async fn ask<T>(
        &self,
        method: Idempotent,
        url: &Url,
        call: &Call<'_>,
        decode: impl Fn(&[u8]) -> Result<T, Cause>,
    ) -> Result<Option<T>, ProviderError> {
        if !is_allowed_origin(url) {
            return Err(ProviderError::InsecureOrigin);
        }
        let out_of_time = |_| ProviderError::Timeout(Cause::new(Kind::NoAnswerWithin(call.within)));
        let method = match method {
            Idempotent::Get => Method::GET,
            Idempotent::Delete => Method::DELETE,
        };
        let attempts = self.attempts(Retry::Always).until(call.deadline);
        let answer = retrying(self.provider, &RandomJitter, attempts, || async {
            if let Some(pace) = &self.pace {
                pace.turn().await;
            }
            let request = self
                .http
                .request(method.clone(), url.clone())
                .header(AUTHORIZATION, call.bearer.header().clone())
                .header(ACCEPT, self.accept.clone());
            let exchange = async {
                timeout_at(
                    call.deadline,
                    self.exchange_or_missing(request, call, &decode),
                )
                .await
                .map_err(out_of_time)?
            };
            self.series.time(exchange).await
        });
        timeout_at(call.deadline, answer)
            .await
            .map_err(out_of_time)?
    }

    async fn exchange_or_missing<T>(
        &self,
        request: RequestBuilder,
        call: &Call<'_>,
        decode: &impl Fn(&[u8]) -> Result<T, Cause>,
    ) -> Result<Option<T>, ProviderError> {
        let response = self.send(request).await?;
        if response.status() == StatusCode::NOT_FOUND {
            let status = StatusCode::NOT_FOUND.as_u16();
            let body = self.body(response).await?;
            return if (call.is_missing)(&body) {
                Ok(None)
            } else {
                Err(ProviderError::Rejected { status })
            };
        }
        self.read(response, decode).await.map(Some)
    }

    /// One attempt: the exchange of `request`, counted and timed from its turn.
    async fn attempt<T>(
        &self,
        request: RequestBuilder,
        decode: &impl Fn(&[u8]) -> Result<T, Cause>,
    ) -> Result<T, ProviderError> {
        if let Some(pace) = &self.pace {
            pace.turn().await;
        }
        self.series.time(self.exchange(request, decode)).await
    }

    async fn exchange<T>(
        &self,
        request: RequestBuilder,
        decode: &impl Fn(&[u8]) -> Result<T, Cause>,
    ) -> Result<T, ProviderError> {
        let response = self.send(request).await?;
        self.read(response, decode).await
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, ProviderError> {
        request.send().await.map_err(|error| self.broke_off(&error))
    }

    /// What `response` says: the error of its status, or its body as `decode` reads it.
    async fn read<T>(
        &self,
        response: Response,
        decode: &impl Fn(&[u8]) -> Result<T, Cause>,
    ) -> Result<T, ProviderError> {
        // A `Retry-After` date counts from the wall clock, on which the source wrote it.
        if let Some(error) =
            error_of_status(response.status(), response.headers(), SystemTime::now())
        {
            return Err(error);
        }
        let body = self.body(response).await?;
        decode(&body).map_err(ProviderError::UnexpectedResponse)
    }

    /// The body of `response`, refused once it passes the limit, whatever its length says.
    async fn body(&self, mut response: Response) -> Result<Vec<u8>, ProviderError> {
        let limit = self.settings.max_body_bytes;
        let too_large = || ProviderError::UnexpectedResponse(Cause::new(Kind::TooLarge(limit)));
        let longest = u64::try_from(limit).unwrap_or(u64::MAX);
        if response
            .content_length()
            .is_some_and(|length| length > longest)
        {
            return Err(too_large());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| self.broke_off(&error))?
        {
            if body.len().saturating_add(chunk.len()) > limit {
                return Err(too_large());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    /// The error of an exchange that broke off before its whole answer, in the adapter's words:
    /// the client's own names the URL, its query included.
    fn broke_off(&self, error: &reqwest::Error) -> ProviderError {
        if error.is_timeout() {
            let kind = if error.is_connect() {
                Kind::NoConnectionWithin(self.settings.connect_timeout)
            } else {
                Kind::NoAnswerWithin(self.settings.request_timeout)
            };
            ProviderError::Timeout(Cause::new(kind))
        } else if error.is_connect() {
            ProviderError::Unavailable(Cause::new(Kind::ConnectionFailed))
        } else {
            ProviderError::Unavailable(Cause::new(Kind::ExchangeFailed))
        }
    }
}

/// The method of a request with a token that is harmless twice.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Idempotent {
    Get,
    Delete,
}

/// What the requests of one call to a source share: its token, the time they have between them, and
/// how the source says that it does not have what was asked for.
pub(crate) struct Call<'a> {
    bearer: &'a BearerToken,
    within: Duration,
    deadline: Instant,
    is_missing: fn(&[u8]) -> bool,
}

impl<'a> Call<'a> {
    /// A call that starts now and ends `within`.
    pub(crate) fn starting(
        bearer: &'a BearerToken,
        within: Duration,
        is_missing: fn(&[u8]) -> bool,
    ) -> Self {
        Self {
            bearer,
            within,
            deadline: Instant::now() + within,
            is_missing,
        }
    }
}

/// Why a provider's client could not be built: a fault of the code that wires it, or of the
/// machine it runs on.
#[derive(Debug, Error)]
pub enum BuildError {
    /// The provider's name is not snake_case: lower-case letters and digits, in words joined by
    /// single underscores, the first word starting with a letter.
    #[error("the provider name `{provider}` is not snake_case")]
    NotSnakeCase {
        /// The name.
        provider: &'static str,
    },
    /// The base URL the provider was given is not an `https` URL, nor an `http` one on a loopback
    /// host. The sentence does not quote it, since a URL can hold a key.
    #[error("the base URL of the provider `{provider}` is not https, nor http on a loopback host")]
    BaseUrl {
        /// The provider's name.
        provider: &'static str,
    },
    /// The access token the provider was given is not a bearer token. The sentence does not
    /// quote it, nor does its source.
    #[error("the access token of the provider `{provider}` is not a bearer token")]
    AccessToken {
        /// The provider's name.
        provider: &'static str,
        /// The rule the token breaks.
        #[source]
        source: NotABearerToken,
    },
    /// The client could not be built: its metrics, its TLS configuration or its HTTP client.
    #[error("the client of the provider `{provider}` could not be built")]
    Client {
        /// The provider's name.
        provider: &'static str,
        /// What failed.
        #[source]
        source: Box<dyn StdError + Send + Sync>,
    },
}

/// The TLS configuration of every client: rustls on `ring`, so that neither OpenSSL nor aws-lc is
/// built, with the operating system's root certificates, offering HTTP/1.1 alone.
pub(crate) fn tls_configuration() -> Result<ClientConfig, rustls::Error> {
    Ok(offering_http_1(
        tls_versions()?
            .with_platform_verifier()?
            .with_no_client_auth(),
    ))
}

/// The same configuration, trusting `roots` alone in place of the operating system's: the root of a
/// test's own authority.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn tls_configuration_trusting(
    roots: rustls::RootCertStore,
) -> Result<ClientConfig, rustls::Error> {
    Ok(offering_http_1(
        tls_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ))
}

fn tls_versions() -> Result<ConfigBuilder<ClientConfig, WantsVerifier>, rustls::Error> {
    ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
}

fn offering_http_1(mut configuration: ClientConfig) -> ClientConfig {
    configuration.alpn_protocols = vec![b"http/1.1".to_vec()];
    configuration
}

/// Whether a request may go to `url`: an `https` URL, or an `http` one whose host is loopback, as a
/// recorded source's is.
pub(crate) fn is_allowed_origin(url: &Url) -> bool {
    is_encrypted_or_loopback(url, "https", "http")
}

/// Whether a stream may be opened at `url`: a `wss` URL, or a `ws` one whose host is loopback, as a
/// recorded stream's is.
pub(crate) fn is_allowed_stream(url: &Url) -> bool {
    is_encrypted_or_loopback(url, "wss", "ws")
}

fn is_encrypted_or_loopback(url: &Url, encrypted: &str, plain: &str) -> bool {
    url.host().is_some_and(|host| {
        url.scheme() == encrypted || (url.scheme() == plain && is_loopback(host))
    })
}

/// Whether `host` is the machine itself: `127.0.0.0/8`, `::1` or `localhost`, in any case. Under a
/// scheme the URL standard does not know, as `smtp`, an IPv4 address comes as a name, so a name
/// that reads as an address counts as that address.
pub(crate) fn is_loopback(host: Host<&str>) -> bool {
    match host {
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
        Host::Domain(name) => {
            name.eq_ignore_ascii_case("localhost")
                || name
                    .parse::<IpAddr>()
                    .is_ok_and(|address| address.is_loopback())
        }
    }
}

/// Reads `body` as a JSON document of the type `T`. A failure keeps where in the body it happened,
/// never what the body holds, which serde_json's message quotes.
pub(crate) fn json<T: DeserializeOwned>(body: &[u8]) -> Result<T, Cause> {
    document(body)
}

/// Reads `body` as `json` does, into a type that may borrow from it.
pub(crate) fn document<'a, T: Deserialize<'a>>(body: &'a [u8]) -> Result<T, Cause> {
    serde_json::from_slice(body).map_err(|error| {
        let (line, column) = (error.line(), error.column());
        Cause::new(match error.classify() {
            Category::Eof => Kind::CutShort,
            Category::Data => Kind::NotTheDocument { line, column },
            Category::Syntax | Category::Io => Kind::NotJson { line, column },
        })
    })
}

/// One or more of the characters of an HTTP token: ASCII letters, digits and ``!#$%&'*+-.^_`|~``.
fn is_token(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

/// Lower-case ASCII letters and digits, in words joined by single underscores, the first word
/// starting with a letter.
pub(crate) fn is_snake_case(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_lowercase())
        && name.split('_').all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit())
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::net::Ipv4Addr;

    use prometheus::{Encoder as _, Registry, TextEncoder};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    use super::*;

    #[derive(Debug, Deserialize)]
    struct Document {
        items: Vec<u32>,
    }

    fn metrics() -> ProviderMetrics {
        ProviderMetrics::register(&Registry::new()).unwrap()
    }

    fn user_agent() -> UserAgent {
        UserAgent::new("barras-test", "1.2.3").unwrap()
    }

    fn client(settings: ClientSettings) -> ProviderClient {
        ProviderClient::new("sample", &user_agent(), settings, &metrics()).unwrap()
    }

    /// A server on a port of 127.0.0.1 that reads the request on its first connection, its body
    /// included, answers it with `answer`, as written, and hands back its head; and the URL of a
    /// document on it.
    pub(crate) async fn answering_once(answer: &'static [u8]) -> (Url, JoinHandle<String>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).await.unwrap();
                head.push(byte[0]);
            }
            let head = String::from_utf8(head).unwrap();
            // A body left unread would make the close a reset, which can lose the answer.
            let length = head.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            });
            let mut body = vec![0; length.unwrap_or(0)];
            socket.read_exact(&mut body).await.unwrap();
            // The client may close the connection before the answer is all written, as it does
            // past the limit on a body.
            let _ = socket.write_all(answer).await;
            head
        });
        let url = Url::parse(&format!("http://{address}/v1/items?page=1")).unwrap();
        (url, server)
    }

    #[test]
    fn a_provider_s_name_must_be_snake_case() {
        for name in ["sample", "binance_spot", "dane2", "a_1_b"] {
            let built =
                ProviderClient::new(name, &user_agent(), ClientSettings::default(), &metrics());

            assert!(built.is_ok(), "{name}");
        }
        for name in [
            "",
            "Sample",
            "sample-spot",
            "_sample",
            "sample_",
            "a__b",
            "1sample",
            "ñ",
        ] {
            let error =
                ProviderClient::new(name, &user_agent(), ClientSettings::default(), &metrics())
                    .unwrap_err();

            assert!(
                matches!(error, BuildError::NotSnakeCase { .. }),
                "{name}: {error}"
            );
        }
    }

    #[test]
    fn the_http_client_takes_the_tls_configuration_built_on_ring() {
        // reqwest builds no client from a configuration of a rustls it does not link, nor
        // without a crypto provider: so the client built here has both.
        let built = ProviderClient::new(
            "sample",
            &user_agent(),
            ClientSettings::default(),
            &metrics(),
        );

        assert!(built.is_ok(), "{:?}", built.err());
    }

    #[test]
    fn a_user_agent_is_its_binary_and_its_version_each_an_http_token() {
        for (binary, version, expected) in [
            ("barras-api", "0.1.0", "barras-api/0.1.0"),
            (
                "barras-ingest",
                "1.0.0-rc.1+b2",
                "barras-ingest/1.0.0-rc.1+b2",
            ),
            ("a!#$%&'*+-.^_`|~Z", "9", "a!#$%&'*+-.^_`|~Z/9"),
        ] {
            assert_eq!(
                UserAgent::new(binary, version).map(|agent| agent.0),
                Ok(expected.to_owned())
            );
        }
        for (binary, version) in [
            ("", "0.1.0"),
            ("barras-api", ""),
            ("barras api", "0.1.0"),
            ("barras/api", "0.1.0"),
            ("barras-api", "0.1.0 (x)"),
            ("barras-api", "0.1.0\r\nx-key: 1"),
            ("barrás", "0.1.0"),
            ("barras-api", "0.1.0\u{7f}"),
        ] {
            assert_eq!(
                UserAgent::new(binary, version),
                Err(NotAUserAgent),
                "{binary:?} {version:?}"
            );
        }
    }

    #[test]
    fn the_defaults_are_2_seconds_to_connect_10_for_each_of_3_attempts_and_8_mib_of_body() {
        assert_eq!(
            ClientSettings::default(),
            ClientSettings {
                connect_timeout: Duration::from_secs(2),
                request_timeout: Duration::from_secs(10),
                max_body_bytes: 8 * 1024 * 1024,
                attempts: 3,
                longest_retry_after: Duration::from_secs(30),
            }
        );
    }

    #[test]
    fn a_providers_cap_lowers_the_longest_body_and_never_raises_it() {
        let most = |max_body_bytes| ClientSettings {
            max_body_bytes,
            ..ClientSettings::default()
        };
        assert_eq!(most(11).reading_at_most(10), most(10));
        assert_eq!(most(9).reading_at_most(10), most(9));
    }

    #[tokio::test]
    async fn a_request_is_an_http_1_1_get_naming_its_binary_as_its_user_agent_and_nothing_else() {
        let (url, server) = answering_once(
            b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 13\r\n\r\n\
              {\"items\": []}",
        )
        .await;

        let document: Document = client(ClientSettings::default())
            .get_json(&url)
            .await
            .unwrap();

        let head = server.await.unwrap().to_ascii_lowercase();
        let mut lines = head.lines();
        assert_eq!(lines.next(), Some("get /v1/items?page=1 http/1.1"));
        let mut headers: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
        headers.sort_unstable();
        assert_eq!(
            headers,
            [
                "accept: */*".to_owned(),
                format!("host: {}", url.authority()),
                "user-agent: barras-test/1.2.3".to_owned(),
            ]
        );
        assert!(document.items.is_empty());
    }

    #[test]
    fn a_request_may_go_to_an_https_url_or_an_http_one_on_a_loopback_host() {
        for allowed in [
            "https://example.com/v1/items?page=1",
            "https://127.0.0.1/",
            "http://127.0.0.1:8080/v1/items?page=1",
            "http://127.1.2.3/",
            "http://[::1]:8080/",
            "http://localhost:8080/",
            "http://LOCALHOST/",
        ] {
            assert!(
                is_allowed_origin(&Url::parse(allowed).unwrap()),
                "{allowed}"
            );
        }
        for refused in [
            "http://example.com/",
            "http://192.0.2.1/",
            "http://[2001:db8::1]/",
            "http://localhost.example.com/",
            "http://127.0.0.1.example.com/",
            "ftp://127.0.0.1/",
            "ws://localhost/",
            "file:///tmp/sample",
            "mailto:sample@example.com",
        ] {
            assert!(
                !is_allowed_origin(&Url::parse(refused).unwrap()),
                "{refused}"
            );
        }
    }

    #[tokio::test]
    async fn a_plain_http_url_off_the_loopback_host_is_refused_before_any_attempt() {
        let registry = Registry::new();
        let metrics = ProviderMetrics::register(&registry).unwrap();
        let client =
            ProviderClient::new("sample", &user_agent(), ClientSettings::default(), &metrics)
                .unwrap();
        let url = Url::parse("http://provider.invalid/v1/items?key=s3cr3t").unwrap();

        let error = client.get_json::<Document>(&url).await.unwrap_err();

        assert_eq!(error.code(), "PROVIDER_INSECURE_ORIGIN");
        assert_eq!(
            error.to_string(),
            "the request was not sent: its URL is not https or wss, nor http or ws on a loopback host"
        );
        let mut text = Vec::new();
        TextEncoder::new()
            .encode(&registry.gather(), &mut text)
            .unwrap();
        let text = String::from_utf8(text).unwrap();
        assert!(
            text.contains("provider_request_seconds_count{provider=\"sample\"} 0"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn a_post_is_an_http_1_1_post_of_json_with_its_bearer_token_and_nothing_else() {
        let (url, server) = answering_once(
            b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 13\r\n\r\n\
              {\"items\": []}",
        )
        .await;
        let token = BearerToken::new("test-robot-token".to_owned()).unwrap();

        let document: Document = client(ClientSettings::default())
            .post_json(&url, &token, &serde_json::json!({ "items": [1] }))
            .await
            .unwrap();

        let head = server.await.unwrap();
        let mut lines = head.lines();
        assert_eq!(lines.next(), Some("POST /v1/items?page=1 HTTP/1.1"));
        let mut headers: Vec<String> = lines
            .filter(|line| !line.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        headers.sort_unstable();
        assert_eq!(
            headers,
            [
                "accept: application/json".to_owned(),
                "authorization: bearer test-robot-token".to_owned(),
                "content-length: 13".to_owned(),
                "content-type: application/json".to_owned(),
                format!("host: {}", url.authority()),
                "user-agent: barras-test/1.2.3".to_owned(),
            ]
        );
        assert!(document.items.is_empty());
    }

    #[tokio::test]
    async fn a_post_whose_exchange_broke_off_once_sent_is_tried_once_alone() {
        // The server reads the request's head, then closes without an answer: the provider may
        // have acted on it.
        let (url, server) = answering_once(b"").await;
        let token = BearerToken::new("test-robot-token".to_owned()).unwrap();

        let error = client(ClientSettings::default())
            .post_json::<Document>(&url, &token, &serde_json::json!({ "items": [1] }))
            .await
            .unwrap_err();

        assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
        // A second attempt would have found the port closed, and failed in other words.
        assert_eq!(
            std::error::Error::source(&error).unwrap().to_string(),
            "the exchange broke off before the whole answer"
        );
        assert!(server.await.unwrap().starts_with("POST "));
    }

    #[tokio::test]
    async fn a_body_whose_length_passes_the_limit_is_refused_unread() {
        let (url, server) = answering_once(
            b"HTTP/1.1 200 OK\r\ncontent-length: 32\r\n\r\n{\"items\": [1, 2, 3, 4, 5, 6, 7]}",
        )
        .await;
        let settings = ClientSettings {
            max_body_bytes: 31,
            ..ClientSettings::default()
        };

        let error = client(settings)
            .get_json::<Document>(&url)
            .await
            .unwrap_err();

        assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
        assert_eq!(
            std::error::Error::source(&error).unwrap().to_string(),
            "the body is longer than 31 bytes"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_body_without_a_length_is_refused_once_it_passes_the_limit() {
        let (url, server) = answering_once(
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n\
              10\r\n{\"items\": [1, 2,\r\n10\r\n 3, 4, 5, 6, 7]}\r\n0\r\n\r\n",
        )
        .await;
        let settings = ClientSettings {
            max_body_bytes: 20,
            ..ClientSettings::default()
        };

        let error = client(settings)
            .get_json::<Document>(&url)
            .await
            .unwrap_err();

        assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
        assert_eq!(
            std::error::Error::source(&error).unwrap().to_string(),
            "the body is longer than 20 bytes"
        );
        server.await.unwrap();
    }

    #[test]
    fn a_body_that_is_not_the_document_is_told_by_where_it_fails_quoting_nothing_of_it() {
        let failures = [
            &b"<html>s3cr3t</html>"[..],
            br#"{"items": ["s3cr3t"]}"#,
            br#"{"items": [1, 2"#,
        ]
        .map(|body| json::<Document>(body).unwrap_err().to_string());

        assert_eq!(
            failures,
            [
                "the body is not JSON, from line 1, column 1",
                "the body is not the document expected, from line 1, column 19",
                "the body ends before the document does",
            ]
        );
    }

    #[test]
    fn a_body_that_is_the_document_is_read() {
        let document = json::<Document>(br#"{"items": [1, 2], "more": true}"#).unwrap();

        assert_eq!(document.items, [1, 2]);
    }
}
