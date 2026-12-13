//! The mailer against a real SMTP server, a Mailpit container of the test: what reaches it, in
//! plaintext and over STARTTLS, read back through Mailpit's API; and that a certificate the mailer
//! cannot trust ends the session, before a message and with no fallback to plaintext.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::sync::Arc;

use barras_adapter_providers::{ProviderMetrics, SmtpMailer, SmtpSettings, SmtpUrl};
use barras_testkit::{MailpitContainer, TestAuthority};
use prometheus::Registry;
use rustls::crypto::ring;
use rustls::{ClientConfig, RootCertStore};
use serde_json::Value;

const SENDER: &str = "codigos@example.com";
const RECIPIENT: &str = "persona@example.org";
// Outside ASCII, so that what arrives shows the headers and the body encoded and read back whole.
const SUBJECT: &str = "Tu código de Barras";
const TEXT: &str = "Tu código es 123456. Vence en 10 minutos.";

/// A mailer that sends to `container` as [`SENDER`], trusting `extra_root` besides the system's
/// roots.
fn mailer(container: &MailpitContainer, extra_root: Option<String>) -> SmtpMailer {
    let url = SmtpUrl::parse(container.smtp_url()).unwrap();
    let settings = SmtpSettings {
        extra_root,
        ..SmtpSettings::default()
    };
    let metrics = ProviderMetrics::register(&Registry::new()).unwrap();
    SmtpMailer::new(&url, SENDER, settings, &metrics).unwrap()
}

/// The PEM of `authority`'s root, which the mailer takes as its extra root.
fn root_of(authority: &TestAuthority) -> Option<String> {
    Some(std::fs::read_to_string(authority.root_path()).unwrap())
}

/// The JSON that Mailpit's API answers at `path`. Its API is plain HTTP, so the client trusts no
/// root: reqwest asks for a TLS configuration all the same.
async fn api(container: &MailpitContainer, path: &str) -> Value {
    let tls = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(RootCertStore::empty())
        .with_no_client_auth();
    let client = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .build()
        .unwrap();
    let url = format!("{}{path}", container.api_url());
    let response = client.get(url).send().await.unwrap();
    assert_eq!(response.status(), 200);
    serde_json::from_str(&response.text().await.unwrap()).unwrap()
}

/// The one message `container` received, whole.
async fn the_message(container: &MailpitContainer) -> Value {
    let list = api(container, "/api/v1/messages").await;
    assert_eq!(list["total"], 1, "{list}");
    let id = list["messages"][0]["ID"].as_str().unwrap();
    api(container, &format!("/api/v1/message/{id}")).await
}

/// Sends the test's message to `container` and checks what it received.
async fn sends_to(container: &MailpitContainer, extra_root: Option<String>) {
    let mailer = mailer(container, extra_root);
    let email = mailer.compose(RECIPIENT, SUBJECT, TEXT).unwrap();

    mailer.send(&email).await.unwrap();

    let message = the_message(container).await;
    assert_eq!(message["From"]["Name"], "Barras", "{message}");
    assert_eq!(message["From"]["Address"], SENDER, "{message}");
    assert_eq!(message["To"][0]["Address"], RECIPIENT, "{message}");
    assert_eq!(message["Subject"], SUBJECT, "{message}");
    assert_eq!(
        message["Text"].as_str().unwrap().trim_end(),
        TEXT,
        "{message}"
    );
    // An id of the sender's domain, which no other message shares.
    let id = message["MessageID"].as_str().unwrap();
    assert!(id.ends_with("@example.com"), "{id}");
}

/// Sends the test's message to `container`, which must refuse to take it, and checks that the
/// mailer reads the refusal as an outage and that `container` received nothing.
async fn sends_nothing_to(container: &MailpitContainer, extra_root: Option<String>) {
    let mailer = mailer(container, extra_root);
    let email = mailer.compose(RECIPIENT, SUBJECT, TEXT).unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    // The handshake failed: a fallback to plaintext would have met the server's 530, which is
    // PROVIDER_REJECTED.
    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    let list = api(container, "/api/v1/messages").await;
    assert_eq!(list["total"], 0, "{list}");
}

#[tokio::test]
async fn a_message_reaches_a_server_on_loopback_in_plaintext() {
    let container = MailpitContainer::start().await;

    sends_to(&container, None).await;
}

#[tokio::test]
async fn a_message_goes_over_starttls_to_a_server_the_extra_root_vouches_for() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let container = MailpitContainer::start_tls(&authority.server_certificate()).await;

    sends_to(&container, root_of(&authority)).await;
}

#[tokio::test]
async fn a_server_whose_certificate_names_another_host_receives_nothing() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let certificate = authority.server_certificate_for("mail.example.org");
    let container = MailpitContainer::start_tls(&certificate).await;

    sends_nothing_to(&container, root_of(&authority)).await;
}

#[tokio::test]
async fn a_server_whose_root_the_mailer_does_not_trust_receives_nothing() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let container = MailpitContainer::start_tls(&authority.server_certificate()).await;

    sends_nothing_to(&container, None).await;
}
