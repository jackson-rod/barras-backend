//! The mailer: sends an [`OutgoingEmail`] to the SMTP server with the template's retries, a
//! deadline on each attempt, and the provider's metrics (BAR-14 spec §3.3; ADR-0012).

use std::error::Error as StdError;
use std::fmt;
use std::time::Duration;

use lettre::message::Mailbox;
use lettre::transport::smtp::Error as SmtpError;
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Certificate, CertificateStore, Tls, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use lettre::{AsyncSmtpTransport, AsyncTransport as _, Tokio1Executor};
use thiserror::Error;

use super::message::{NotAnAddress, OutgoingEmail, ascii_address, compose};
use super::settings::SmtpSettings;
use super::url::{SmtpUrl, TlsMode};
use crate::error::{Cause, Kind, ProviderError};
use crate::metrics::{ProviderMetrics, Series};
use crate::retry::{Jitter, RandomJitter, retrying};

/// The provider's name, in its metrics and its logs.
const PROVIDER: &str = "smtp";

/// The name the sender shows.
const DISPLAY_NAME: &str = "Barras";

/// The mailer of one sender to one SMTP server:
///
/// - the transport, built once: TLS as the URL's mode says, verified against the system's roots
///   and the settings' extra root, on rustls and `ring`; the sender's domain as its EHLO name; the
///   URL's user and password, when it has them;
/// - one connection per attempt, opened within the connect timeout, and the attempt within the
///   send's deadline;
/// - a reply 4xx, a session that ended early or a deadline passed made again, at most three
///   attempts in all, and a reply 5xx refused at once;
/// - each attempt counted and timed in the metrics of the provider `smtp`.
///
/// It shows its host and its mode alone.
pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    sender: Mailbox,
    domain: String,
    host: String,
    mode: TlsMode,
    connect_timeout: Duration,
    send_deadline: Duration,
    series: Series,
    jitter: Box<dyn Jitter>,
}

/// Why the mailer could not be built: a fault of its configuration or of the code that wires it.
#[derive(Debug, Error)]
pub enum SmtpBuildError {
    /// The sender is not an email address in ASCII. The sentence does not quote it.
    #[error("the sender is not an email address")]
    Sender,
    /// The extra root holds no certificate in PEM.
    #[error("the extra root is not a certificate in PEM")]
    ExtraRoot,
    /// The TLS of the mailer could not be set up: an extra root, read as PEM, that is no
    /// certificate it can trust.
    #[error("the TLS of the mailer could not be set up")]
    Tls(#[source] Box<dyn StdError + Send + Sync>),
    /// The mailer's metrics could not be made.
    #[error("the metrics of the mailer could not be made")]
    Metrics(#[source] Box<dyn StdError + Send + Sync>),
}

impl SmtpMailer {
    /// The mailer from `sender`, shown as "Barras", to the server of `url`. Its series are made
    /// now, at zero.
    pub fn new(
        url: &SmtpUrl,
        sender: &str,
        settings: SmtpSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, SmtpBuildError> {
        Self::with_jitter(url, sender, settings, metrics, Box::new(RandomJitter))
    }

    /// The same, waiting between attempts as `jitter` draws.
    pub(crate) fn with_jitter(
        url: &SmtpUrl,
        sender: &str,
        settings: SmtpSettings,
        metrics: &ProviderMetrics,
        jitter: Box<dyn Jitter>,
    ) -> Result<Self, SmtpBuildError> {
        let address = ascii_address(sender).ok_or(SmtpBuildError::Sender)?;
        let domain = address.domain().to_owned();
        let series = metrics
            .of(PROVIDER)
            .map_err(|error| SmtpBuildError::Metrics(error.into()))?;
        let mut transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&url.host)
            // Always named, since the builder's own default is 25, which no submission uses.
            .port(url.port)
            .timeout(Some(settings.connect_timeout))
            .hello_name(ClientId::Domain(domain.clone()))
            .tls(tls(url, settings.extra_root.as_deref())?);
        if let Some((user, password)) = &url.credentials {
            transport = transport.credentials(Credentials::new(user.clone(), password.clone()));
        }
        Ok(Self {
            transport: transport.build(),
            sender: Mailbox::new(Some(DISPLAY_NAME.to_owned()), address),
            domain,
            host: url.host.clone(),
            mode: url.mode,
            connect_timeout: settings.connect_timeout,
            send_deadline: settings.send_deadline,
            series,
            jitter,
        })
    }

    /// The plain-text email from the mailer's sender to `to`.
    pub fn compose(
        &self,
        to: &str,
        subject: &str,
        text: &str,
    ) -> Result<OutgoingEmail, NotAnAddress> {
        compose(&self.sender, &self.domain, to, subject, text)
    }

    /// Sends `email`, making the attempts the template allows. An attempt that timed out may have
    /// delivered it, so the person may get it twice: the same bytes, with the same `Message-ID`.
    pub async fn send(&self, email: &OutgoingEmail) -> Result<(), ProviderError> {
        retrying(PROVIDER, self.jitter.as_ref(), || self.attempt(email)).await
    }

    /// One attempt, within the send's deadline, counted and timed.
    async fn attempt(&self, email: &OutgoingEmail) -> Result<(), ProviderError> {
        self.series
            .time(async {
                let sent = self.transport.send_raw(&email.envelope, &email.bytes);
                match tokio::time::timeout(self.send_deadline, sent).await {
                    Ok(Ok(_)) => Ok(()),
                    Ok(Err(error)) => Err(failure(&error, self.connect_timeout)),
                    Err(_) => Err(ProviderError::Timeout(Cause::new(Kind::NoAnswerWithin(
                        self.send_deadline,
                    )))),
                }
            })
            .await
    }
}

impl fmt::Debug for SmtpMailer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpMailer")
            .field("host", &self.host)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

/// The TLS of the URL's mode, verified against the system's roots and `extra_root`.
fn tls(url: &SmtpUrl, extra_root: Option<&str>) -> Result<Tls, SmtpBuildError> {
    let mut parameters =
        TlsParameters::builder(url.host.clone()).certificate_store(CertificateStore::Default);
    if let Some(pem) = extra_root {
        let root = Certificate::from_pem(pem.as_bytes()).map_err(|_| SmtpBuildError::ExtraRoot)?;
        parameters = parameters.add_root_certificate(root);
    }
    let parameters = parameters
        .build_rustls()
        .map_err(|error| SmtpBuildError::Tls(error.into()))?;
    Ok(match url.mode {
        TlsMode::Wrapper => Tls::Wrapper(parameters),
        TlsMode::Required => Tls::Required(parameters),
        TlsMode::Opportunistic => Tls::Opportunistic(parameters),
    })
}

/// The [`ProviderError`] of an attempt that ended with `error`: a reply 5xx is refused for good; a
/// reply 4xx, no connection within `connect_timeout`, or a session that ended otherwise, as a
/// connection refused or a TLS failure, may pass on another attempt. lettre's error is not kept,
/// since its text quotes the server's reply.
fn failure(error: &SmtpError, connect_timeout: Duration) -> ProviderError {
    match error.status() {
        Some(code) if error.is_permanent() => ProviderError::Rejected {
            status: code.into(),
        },
        Some(code) => ProviderError::Unavailable(Cause::new(Kind::Status(code.into()))),
        None if error.is_timeout() => {
            ProviderError::Timeout(Cause::new(Kind::NoConnectionWithin(connect_timeout)))
        }
        None => ProviderError::Unavailable(Cause::new(Kind::SessionEnded)),
    }
}
