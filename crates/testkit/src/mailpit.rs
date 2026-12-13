//! A Mailpit container per test, from the image of the `mailpit` service of `compose.yaml`: an
//! SMTP server that keeps every message it receives and shows them through its HTTP API, in
//! plaintext or requiring STARTTLS.

use std::borrow::Cow;
use std::time::{Duration, Instant};

use testcontainers::core::{ContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, Image, ImageExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout};

use crate::authority::ServerCertificate;
use crate::compose::compose_image;
use crate::container::{LABEL, publish_on_loopback, start_failure};

/// Where Mailpit takes SMTP inside the container.
const SMTP: ContainerPort = ContainerPort::Tcp(1025);

/// Where it serves its web UI and its API.
const API: ContainerPort = ContainerPort::Tcp(8025);

/// Where a container that offers STARTTLS finds its certificate and its key.
const TLS_DELIVERED: &str = "/tls";

/// How long Mailpit may take to answer on both ports; it takes well under a second.
const START_LIMIT: Duration = Duration::from_secs(30);

/// How long one check of a port may take.
const CHECK_LIMIT: Duration = Duration::from_secs(1);

/// How often the ports are checked.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// What a port answers once Mailpit serves it: the SMTP greeting, and the status line of its
/// readiness route, asked over HTTP/1.0.
const SMTP_READY: (&[u8], &[u8]) = (b"", b"220 ");
const API_READY: (&[u8], &[u8]) = (b"GET /readyz HTTP/1.0\r\n\r\n", b"HTTP/1.0 200");

/// A Mailpit container that one test started, holding no message. Each test starts its own, so
/// no test sees another's messages.
///
/// Dropping it removes the container, also while a failed test unwinds; it must be dropped
/// inside the tokio runtime that started it. A test stopped with SIGTERM or SIGINT removes its
/// containers too. Only SIGKILL leaves one behind, which the label `barras-test=1` finds.
#[derive(Debug)]
pub struct MailpitContainer {
    container: ContainerAsync<ThrowawayMailpit>,
    smtp_url: String,
    api_url: String,
}

impl MailpitContainer {
    /// Starts a container from the image of the `mailpit` service of `compose.yaml`, and waits
    /// until it answers on its SMTP port and its API. Both are published on `127.0.0.1` alone,
    /// at ports Docker picks: its API asks no password. The test fails when Docker is not
    /// running: a test that skipped itself would hide a failure.
    pub async fn start() -> Self {
        Self::start_as(None).await
    }

    /// [`start`](Self::start), with a server that offers STARTTLS with `certificate`, which a
    /// [`TestAuthority`](crate::TestAuthority) signed, and requires it: a message sent before it
    /// is refused with 530. Its URL stays `smtp://`, since the session starts in plaintext.
    pub async fn start_tls(certificate: &ServerCertificate) -> Self {
        Self::start_as(Some(certificate)).await
    }

    async fn start_as(certificate: Option<&ServerCertificate>) -> Self {
        let (name, tag) = compose_image("mailpit");
        let arguments = if certificate.is_some() {
            vec![
                "--smtp-tls-cert".to_owned(),
                format!("{TLS_DELIVERED}/server.crt"),
                "--smtp-tls-key".to_owned(),
                format!("{TLS_DELIVERED}/server.key"),
                "--smtp-require-starttls".to_owned(),
            ]
        } else {
            Vec::new()
        };
        let image = ThrowawayMailpit {
            name,
            tag,
            arguments,
        };
        let mut request = image
            .with_label(LABEL.0, LABEL.1)
            .with_host_config_modifier(publish_on_loopback(&[(SMTP, None), (API, None)]));
        if let Some(certificate) = certificate {
            request = request
                .with_copy_to(
                    format!("{TLS_DELIVERED}/server.crt"),
                    certificate.certificate_pem().as_bytes().to_vec(),
                )
                .with_copy_to(
                    format!("{TLS_DELIVERED}/server.key"),
                    certificate.key_pem().as_bytes().to_vec(),
                );
        }
        let container = request
            .start()
            .await
            .unwrap_or_else(|error| panic!("{}", start_failure("a Mailpit container", &error)));
        let smtp_port = published(&container, SMTP).await;
        let api_port = published(&container, API).await;
        wait_until_serving(&container, smtp_port, api_port).await;
        Self {
            container,
            smtp_url: format!("smtp://127.0.0.1:{smtp_port}"),
            api_url: format!("http://127.0.0.1:{api_port}"),
        }
    }

    /// The URL of its SMTP server, `smtp://127.0.0.1:<port>`, which asks no password.
    pub fn smtp_url(&self) -> &str {
        &self.smtp_url
    }

    /// The URL of its web UI and API, `http://127.0.0.1:<port>`, under which its messages are
    /// at `/api/v1/messages`.
    pub fn api_url(&self) -> &str {
        &self.api_url
    }

    /// The container's id, for a test that asks Docker about it.
    pub fn id(&self) -> &str {
        self.container.id()
    }
}

async fn published(container: &ContainerAsync<ThrowawayMailpit>, port: ContainerPort) -> u16 {
    container
        .get_host_port_ipv4(port)
        .await
        .unwrap_or_else(|error| panic!("the container publishes no port for {port}: {error}"))
}

/// Waits until Mailpit answers on both ports. Mailpit logs that each server starts just before
/// it listens, and Docker's proxy can take a connection to a published port before anything
/// listens behind it, so only an answer read back shows that a port is served.
async fn wait_until_serving(
    container: &ContainerAsync<ThrowawayMailpit>,
    smtp_port: u16,
    api_port: u16,
) {
    let start = Instant::now();
    while !(answers(smtp_port, SMTP_READY).await && answers(api_port, API_READY).await) {
        if start.elapsed() > START_LIMIT {
            let output = container.stdout_to_vec().await.unwrap_or_default();
            panic!(
                "Mailpit did not answer on its ports within {START_LIMIT:?}; it printed:\n{}",
                String::from_utf8_lossy(&output)
            );
        }
        sleep(POLL_INTERVAL).await;
    }
}

/// Whether the server at `port` of `127.0.0.1`, sent `request`, answers bytes that start with
/// `expected`, within [`CHECK_LIMIT`].
async fn answers(port: u16, (request, expected): (&[u8], &[u8])) -> bool {
    let exchange = async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
        stream.write_all(request).await.ok()?;
        let mut answer = vec![0; expected.len()];
        stream.read_exact(&mut answer).await.ok()?;
        Some(answer == expected)
    };
    matches!(timeout(CHECK_LIMIT, exchange).await, Ok(Some(true)))
}

/// The image of `compose.yaml`, run with its own entrypoint, `/mailpit`, and `arguments`.
#[derive(Debug)]
struct ThrowawayMailpit {
    name: String,
    tag: String,
    arguments: Vec<String>,
}

impl Image for ThrowawayMailpit {
    fn name(&self) -> &str {
        &self.name
    }

    fn tag(&self) -> &str {
        &self.tag
    }

    /// None: Mailpit logs before it listens, so `start_as` checks the ports themselves.
    fn ready_conditions(&self) -> Vec<WaitFor> {
        Vec::new()
    }

    fn cmd(&self) -> impl IntoIterator<Item = impl Into<Cow<'_, str>>> {
        self.arguments.iter().map(String::as_str)
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[SMTP, API]
    }
}
