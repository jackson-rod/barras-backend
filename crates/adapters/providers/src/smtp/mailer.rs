//! The mailer: sends an [`OutgoingEmail`] to the SMTP server with the template's retries, a
//! deadline on each attempt, and the provider's metrics (BAR-14 spec §3.3; ADR-0012).

use std::error::Error as StdError;
use std::fmt;
use std::time::Duration;

use lettre::message::Mailbox;
use lettre::transport::smtp::Error as SmtpError;
use lettre::transport::smtp::authentication::{Credentials, DEFAULT_MECHANISMS};
use lettre::transport::smtp::client::{
    AsyncSmtpConnection, Certificate, CertificateStore, TlsParameters,
};
use lettre::transport::smtp::extension::ClientId;
use thiserror::Error;
use tokio::time::{Instant, timeout};

use super::message::{NotAnAddress, OutgoingEmail, ascii_address, compose};
use super::settings::SmtpSettings;
use super::url::{SmtpUrl, TlsMode};
use crate::error::{Cause, Kind, ProviderError};
use crate::metrics::{ProviderMetrics, Series};
use crate::retry::{ATTEMPTS, Attempts, Jitter, RandomJitter, Retry, retrying};

/// The provider's name, in its metrics and its logs.
const PROVIDER: &str = "smtp";

/// The name the sender shows.
const DISPLAY_NAME: &str = "Barras";

/// The mailer of one sender to one SMTP server:
///
/// - TLS as the URL's mode says, verified against the system's roots and the settings' extra root,
///   on rustls and `ring`; the sender's domain as its EHLO name; the URL's user and password, when
///   it has them, sent once the connection is secured as the mode says;
/// - one connection per attempt, opened within the connect timeout, and the attempt within the
///   send's deadline, which it has met once the server answers the message: the QUIT that follows
///   gets what is left of it, and whatever that QUIT meets, the attempt has succeeded;
/// - a reply 4xx, a session that ended early or a deadline passed made again, at most three
///   attempts in all, and a reply 5xx refused at once;
/// - each attempt counted and timed in the metrics of the provider `smtp`.
///
/// It shows its host and its mode alone.
pub struct SmtpMailer {
    host: String,
    port: u16,
    mode: TlsMode,
    tls: TlsParameters,
    hello: ClientId,
    credentials: Option<Credentials>,
    sender: Mailbox,
    domain: String,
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
        Ok(Self {
            host: url.host.clone(),
            port: url.port,
            mode: url.mode,
            tls: tls(&url.host, settings.extra_root.as_deref())?,
            hello: ClientId::Domain(domain.clone()),
            credentials: url
                .credentials
                .as_ref()
                .map(|(user, password)| Credentials::new(user.clone(), password.clone())),
            sender: Mailbox::new(Some(DISPLAY_NAME.to_owned()), address),
            domain,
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
        let attempts = Attempts::at_most(ATTEMPTS, Retry::Always);
        retrying(PROVIDER, self.jitter.as_ref(), attempts, || {
            self.attempt(email)
        })
        .await
    }

    /// One attempt, within the send's deadline, counted and timed.
    async fn attempt(&self, email: &OutgoingEmail) -> Result<(), ProviderError> {
        self.series
            .time(async {
                let started = Instant::now();
                match timeout(self.send_deadline, self.deliver(email)).await {
                    Ok(Ok(mut connection)) => {
                        // The server has taken the message, so the QUIT's outcome changes nothing:
                        // lettre waits for its answer without a limit, and an attempt it made fail
                        // would send the message again.
                        let left = self.send_deadline.saturating_sub(started.elapsed());
                        let _quit = timeout(left, connection.abort()).await;
                        Ok(())
                    }
                    Ok(Err(error)) => Err(failure(&error, self.connect_timeout)),
                    Err(_) => Err(ProviderError::Timeout(Cause::new(Kind::NoAnswerWithin(
                        self.send_deadline,
                    )))),
                }
            })
            .await
    }

    /// One session up to the server's answer to the message: the connection, secured as the URL's
    /// mode says; the sign-in, when the URL has credentials; then `email`. A failure ends the
    /// session at once, lettre's QUIT included.
    async fn deliver(&self, email: &OutgoingEmail) -> Result<AsyncSmtpConnection, SmtpError> {
        let from_the_first_byte = (self.mode == TlsMode::Wrapper).then(|| self.tls.clone());
        let mut connection = AsyncSmtpConnection::connect_tokio1(
            (self.host.as_str(), self.port),
            Some(self.connect_timeout),
            &self.hello,
            from_the_first_byte,
            None,
        )
        .await?;
        if upgrades(self.mode, connection.can_starttls()) {
            connection.starttls(self.tls.clone(), &self.hello).await?;
        }
        if let Some(credentials) = &self.credentials {
            connection.auth(DEFAULT_MECHANISMS, credentials).await?;
        }
        connection.send(&email.envelope, &email.bytes).await?;
        Ok(connection)
    }
}

/// Whether a connection in `mode` upgrades with STARTTLS, its server `offering` it or not: always
/// when it is required, since lettre then refuses a server that does not offer it, before anything
/// else is sent; when it is offered, on a loopback host; never on TLS from the first byte.
pub(crate) fn upgrades(mode: TlsMode, offering: bool) -> bool {
    match mode {
        TlsMode::Required => true,
        TlsMode::Opportunistic => offering,
        TlsMode::Wrapper => false,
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

/// The TLS of a connection to `host`, verified against the system's roots and `extra_root`.
fn tls(host: &str, extra_root: Option<&str>) -> Result<TlsParameters, SmtpBuildError> {
    let mut parameters =
        TlsParameters::builder(host.to_owned()).certificate_store(CertificateStore::Default);
    if let Some(pem) = extra_root {
        let root = Certificate::from_pem(pem.as_bytes()).map_err(|_| SmtpBuildError::ExtraRoot)?;
        parameters = parameters.add_root_certificate(root);
    }
    parameters
        .build_rustls()
        .map_err(|error| SmtpBuildError::Tls(error.into()))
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
