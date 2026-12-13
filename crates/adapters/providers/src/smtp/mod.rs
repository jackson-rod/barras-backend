//! Email over SMTP (BAR-14 spec §3.3): the URL of the server, the mailer's settings, the email it
//! builds once, and the mailer that sends it with the template's retries, deadline and metrics.

mod mailer;
mod message;
mod settings;
mod url;

pub use self::mailer::{SmtpBuildError, SmtpMailer};
pub use self::message::{NotAnAddress, OutgoingEmail};
pub use self::settings::SmtpSettings;
// Only the tests read a URL's mode, and the mailer's choice by it.
#[cfg(test)]
pub(crate) use self::mailer::upgrades;
#[cfg(test)]
pub(crate) use self::url::TlsMode;
pub use self::url::{SmtpUrl, SmtpUrlError};
