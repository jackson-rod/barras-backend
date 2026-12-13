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
        let (mode, default_port) = scheme(&url)?;
        let host = url
            .host()
            .filter(|host| *host != Host::Domain(""))
            .ok_or(SmtpUrlError::NoHost)?;
        nothing_but_the_server(&url)?;
        Ok(Self {
            mode: match mode {
                TlsMode::Required if is_loopback(host.clone()) => TlsMode::Opportunistic,
                mode => mode,
            },
            host: name(host),
            port: url.port().unwrap_or(default_port),
            credentials: credentials(&url)?,
        })
    }
}

/// `host` as a socket address and a certificate name it: an IPv6 address without its brackets.
fn name(host: Host<&str>) -> String {
    match host {
        Host::Ipv6(address) => address.to_string(),
        host => host.to_string(),
    }
}

/// The mode and the default port of `url`'s scheme.
fn scheme(url: &Url) -> Result<(TlsMode, u16), SmtpUrlError> {
    match url.scheme() {
        "smtps" => Ok((TlsMode::Wrapper, 465)),
        "smtp" => Ok((TlsMode::Required, 587)),
        _ => Err(SmtpUrlError::NotSmtp),
    }
}

/// Refuses a path, a query string or a fragment, which no SMTP server reads.
fn nothing_but_the_server(url: &Url) -> Result<(), SmtpUrlError> {
    if !matches!(url.path(), "" | "/") {
        Err(SmtpUrlError::HasPath)
    } else if url.query().is_some() {
        Err(SmtpUrlError::HasQuery)
    } else if url.fragment().is_some() {
        Err(SmtpUrlError::HasFragment)
    } else {
        Ok(())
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
