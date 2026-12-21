//! Identity's `DeletionMailer` over the SMTP mailer of the providers' adapter: the warnings and the
//! last emails of `purge_accounts`, sent on the job's own run, one at a time, since the job waits
//! for each to know whether the warning left (BAR-97 spec §3.11). No queue stands between them, as
//! in `barras-api`: no request waits on this mail server.

use std::error::Error;
use std::fmt;

use async_trait::async_trait;
use barras_adapter_providers::SmtpMailer;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::identity_email::IdentityEmail;
use barras_identity::ports::DeletionMailer;

/// The code of the log alone for a recipient the mail server cannot take, as `barras-api` logs it.
const NOT_AN_ADDRESS: &str = "MAIL_NOT_AN_ADDRESS";

/// Sends identity's deletion emails through the mail server of `INGEST_SMTP_URL`.
pub(crate) struct SmtpDeletionMailer(SmtpMailer);

impl SmtpDeletionMailer {
    pub(crate) fn new(mailer: SmtpMailer) -> Self {
        Self(mailer)
    }

    /// The email sent, or the stable code of why not: the mailer's own retries are spent by then.
    async fn deliver(&self, email: &IdentityEmail) -> Result<(), &'static str> {
        let outgoing = self
            .0
            .compose(email.to().as_str(), email.subject(), email.text())
            .map_err(|_| NOT_AN_ADDRESS)?;
        self.0.send(&outgoing).await.map_err(|error| error.code())
    }
}

/// A failure is logged here, at `warn`, by the email's kind and the failure's code, never the
/// address, since the use case counts it but logs nothing (spec §3.11).
#[async_trait]
impl DeletionMailer for SmtpDeletionMailer {
    async fn send(&self, email: IdentityEmail) -> Result<(), IdentityError> {
        self.deliver(&email).await.map_err(|code| {
            tracing::warn!(email = email.kind().code(), code, "an email was not sent");
            IdentityError::Unavailable(Box::new(NotSent(code)))
        })
    }
}

/// Why an email was not sent, by the failure's code alone: the mailer's error holds no address,
/// but the code is all the job needs.
#[derive(Debug)]
struct NotSent(&'static str);

impl fmt::Display for NotSent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the email was not sent: {}", self.0)
    }
}

impl Error for NotSent {}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use barras_adapter_http::Metrics;
    use barras_adapter_providers::{ProviderMetrics, SmtpSettings, SmtpUrl};
    use barras_bootstrap::with_sources;
    use barras_identity::domain::email_address::EmailAddress;
    use barras_kernel::AppError;
    use serde_json::json;
    use time::OffsetDateTime;

    use super::*;
    use crate::SERVICE;
    use crate::tests::support::logged;

    /// A mailer whose server is a closed port of the loopback interface, so every attempt fails at
    /// once.
    fn mailer_at_a_closed_port() -> SmtpDeletionMailer {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = SmtpUrl::parse(&format!("smtp://127.0.0.1:{port}")).unwrap();
        let metrics = Metrics::new(SERVICE).unwrap();
        let provider_metrics = ProviderMetrics::register(metrics.registry()).unwrap();
        let mailer = SmtpMailer::new(
            &url,
            "no-reply@barras.test",
            SmtpSettings::default(),
            &provider_metrics,
        )
        .unwrap();
        SmtpDeletionMailer::new(mailer)
    }

    fn warning(address: &str) -> IdentityEmail {
        let due_at = OffsetDateTime::UNIX_EPOCH;
        IdentityEmail::deletion_warning(EmailAddress::parse(address).unwrap(), due_at)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_send_that_fails_logs_the_kind_and_the_code_and_never_the_address() {
        let mailer = mailer_at_a_closed_port();

        let (sent, text, lines) = logged(mailer.send(warning("persona@barras.example"))).await;

        let error = sent.unwrap_err();
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        assert!(with_sources(&error).ends_with("the email was not sent: PROVIDER_UNAVAILABLE"));
        // The mailer's own retries log theirs before; the bridge's line is the last.
        let not_sent: Vec<_> = lines
            .iter()
            .filter(|line| line["fields"]["message"] == "an email was not sent")
            .collect();
        assert_eq!(not_sent.len(), 1, "{text}");
        assert_eq!(not_sent[0]["level"], "WARN");
        assert_eq!(
            not_sent[0]["fields"],
            json!({
                "message": "an email was not sent",
                "email": "deletion_warning",
                "code": "PROVIDER_UNAVAILABLE",
            })
        );
        assert!(!text.contains("persona"), "{text}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_recipient_the_mail_server_cannot_take_is_not_sent_and_named_by_its_code() {
        let mailer = mailer_at_a_closed_port();
        let last = IdentityEmail::deletion_completed(
            EmailAddress::parse("persona(yo)@barras.example").unwrap(),
        );

        let (sent, text, lines) = logged(mailer.send(last)).await;

        assert_eq!(sent.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
        assert_eq!(lines.len(), 1, "{text}");
        assert_eq!(lines[0]["level"], "WARN");
        assert_eq!(lines[0]["fields"]["email"], "deletion_completed");
        assert_eq!(lines[0]["fields"]["code"], "MAIL_NOT_AN_ADDRESS");
        assert!(!text.contains("persona"), "{text}");
    }
}
