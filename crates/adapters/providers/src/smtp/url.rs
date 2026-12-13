//! The URL of the SMTP server, read once, at start (BAR-14 spec §3.3).

use std::borrow::Cow;
use std::fmt;

use percent_encoding::percent_decode_str;
use thiserror::Error;
use url::{Host, Url};

use crate::client::is_loopback;

/// How the connection to the server is secured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TlsMode {
    /// TLS from the first byte: `smtps://`.
    Wrapper,
    /// STARTTLS, or nothing is sent: `smtp://` on any host but a loopback one.
    Required,
    /// STARTTLS when the server offers it, verified as any other, and plaintext when it does not:
    /// `smtp://` on a loopback host, as a local or a test's server. A certificate refused during
    /// the upgrade fails the attempt; it never falls back to plaintext.
    Opportunistic,
}

/// The URL of the SMTP server: `smtps://` for TLS from the first byte, on port 465 unless it says
/// another; `smtp://` for STARTTLS, on port 587 unless it says another, which only a loopback host
/// may go without when its server offers none. A user and a password, percent-encoded, sign in.
/// It shows its host, its port and its mode alone.
pub struct SmtpUrl {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) mode: TlsMode,
    pub(crate) credentials: Option<(String, String)>,
}

/// Why a text is not the URL of an SMTP server. The sentence never quotes the text, which can hold
/// a password.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum SmtpUrlError {
    /// Not a URL.
    #[error("it is not a URL")]
    NotAUrl,
    /// A URL whose scheme is neither `smtp` nor `smtps`.
    #[error("its scheme is not smtp or smtps")]
    NotSmtp,
    /// A URL that names no host.
    #[error("it names no host")]
    NoHost,
    /// A URL with a path, which no SMTP server reads.
    #[error("it has a path")]
    HasPath,
    /// A URL with a query string, an empty one included.
    #[error("it has a query string")]
    HasQuery,
    /// A URL with a fragment, an empty one included.
    #[error("it has a fragment")]
    HasFragment,
    /// A user without a password, a password without a user, or either not UTF-8 once decoded.
    #[error("its user and password are not both given, or are not UTF-8 once decoded")]
    Credentials,
}

impl SmtpUrl {
    /// Reads `text` as the URL of an SMTP server.
    pub fn parse(text: &str) -> Result<Self, SmtpUrlError> {
        let url = Url::parse(text).map_err(|_| SmtpUrlError::NotAUrl)?;
        let (mode, default_port) = match url.scheme() {
            "smtps" => (TlsMode::Wrapper, 465),
            "smtp" => (TlsMode::Required, 587),
            _ => return Err(SmtpUrlError::NotSmtp),
        };
        let host = url
            .host()
            .filter(|host| *host != Host::Domain(""))
            .ok_or(SmtpUrlError::NoHost)?;
        if !matches!(url.path(), "" | "/") {
            return Err(SmtpUrlError::HasPath);
        }
        if url.query().is_some() {
            return Err(SmtpUrlError::HasQuery);
        }
        if url.fragment().is_some() {
            return Err(SmtpUrlError::HasFragment);
        }
        let mode = match mode {
            TlsMode::Required if is_loopback(host.clone()) => TlsMode::Opportunistic,
            mode => mode,
        };
        Ok(Self {
            host: match host {
                // Without its brackets, as a socket address and a certificate name it.
                Host::Ipv6(address) => address.to_string(),
                host => host.to_string(),
            },
            port: url.port().unwrap_or(default_port),
            mode,
            credentials: credentials(&url)?,
        })
    }
}

impl fmt::Debug for SmtpUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpUrl")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

/// The user and the password of `url`, decoded: both or neither.
fn credentials(url: &Url) -> Result<Option<(String, String)>, SmtpUrlError> {
    match (url.username(), url.password()) {
        ("", None) => Ok(None),
        ("", Some(_)) | (_, None) => Err(SmtpUrlError::Credentials),
        (user, Some(password)) => Ok(Some((decoded(user)?, decoded(password)?))),
    }
}

/// `text`, percent-decoded, as UTF-8.
fn decoded(text: &str) -> Result<String, SmtpUrlError> {
    percent_decode_str(text)
        .decode_utf8()
        .map(Cow::into_owned)
        .map_err(|_| SmtpUrlError::Credentials)
}
