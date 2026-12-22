//! The URL a provider's source is read from, by the rule of every provider's URL (ADR-0035), and
//! that of a source's stream (ADR-0048).

use std::fmt;

use thiserror::Error;
use url::Url;

use crate::client::{is_allowed_origin, is_allowed_stream};

/// The URL a provider's source is read from, whole: an `https` URL, or an `http` one on a loopback
/// host, as a recorded source's, the rule of every provider's URL (ADR-0035). The configuration
/// reads it at start, so that a URL the source would refuse stops the binary, named. It shows its
/// host alone.
#[derive(Clone)]
pub struct SourceUrl(Url);

/// Why a text is not the URL of a source. The sentence never quotes the text.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum SourceUrlError {
    /// Not a URL.
    #[error("it is not a URL")]
    NotAUrl,
    /// A URL that is not `https`, nor `http` on a loopback host.
    #[error("it is not https, nor http on a loopback host")]
    NotHttps,
    /// A stream's URL that is not `wss`, nor `ws` on a loopback host.
    #[error("it is not wss, nor ws on a loopback host")]
    NotWss,
}

impl SourceUrl {
    /// Reads `text` as the URL of a source.
    pub fn parse(text: &str) -> Result<Self, SourceUrlError> {
        let url = Url::parse(text).map_err(|_| SourceUrlError::NotAUrl)?;
        if is_allowed_origin(&url) {
            Ok(Self(url))
        } else {
            Err(SourceUrlError::NotHttps)
        }
    }

    /// The URL, as a provider's constructor takes it.
    pub fn url(&self) -> &Url {
        &self.0
    }
}

/// Names the host alone: a URL's user, path and query can hold a secret.
impl fmt::Debug for SourceUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceUrl")
            .field("host", &self.0.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

/// The URL of a source's stream: a `wss` URL, or a `ws` one on a loopback host, as a recorded
/// stream's. The configuration reads it at start, as it reads a [`SourceUrl`]. It shows its host
/// alone.
#[derive(Clone)]
pub struct StreamUrl(Url);

impl StreamUrl {
    /// Reads `text` as the URL of a source's stream.
    pub fn parse(text: &str) -> Result<Self, SourceUrlError> {
        let url = Url::parse(text).map_err(|_| SourceUrlError::NotAUrl)?;
        if is_allowed_stream(&url) {
            Ok(Self(url))
        } else {
            Err(SourceUrlError::NotWss)
        }
    }

    /// The URL, as a stream's client takes it.
    pub fn url(&self) -> &Url {
        &self.0
    }
}

/// Names the host alone: a URL's user, path and query can hold a secret.
impl fmt::Debug for StreamUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamUrl")
            .field("host", &self.0.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_url_is_https_or_http_on_a_loopback_host() {
        for text in [
            "https://appleid.apple.com/auth/keys",
            "https://www.googleapis.com/oauth2/v3/certs",
            "http://127.0.0.1:9/keys",
            "http://localhost:9/keys",
            "http://[::1]:9/keys",
        ] {
            let url = SourceUrl::parse(text).unwrap();

            assert_eq!(url.url().as_str(), text);
        }
    }

    #[test]
    fn a_source_url_of_another_shape_is_refused_by_a_sentence_that_quotes_none_of_it() {
        for (text, refused, sentence) in [
            ("", SourceUrlError::NotAUrl, "it is not a URL"),
            ("s3cr3t", SourceUrlError::NotAUrl, "it is not a URL"),
            (
                "http://appleid.apple.com/s3cr3t",
                SourceUrlError::NotHttps,
                "it is not https, nor http on a loopback host",
            ),
            (
                "ftp://127.0.0.1/s3cr3t",
                SourceUrlError::NotHttps,
                "it is not https, nor http on a loopback host",
            ),
        ] {
            let error = SourceUrl::parse(text).err();

            assert_eq!(error, Some(refused), "{text}");
            assert_eq!(refused.to_string(), sentence);
        }
    }

    #[test]
    fn a_stream_url_is_wss_or_ws_on_a_loopback_host() {
        for text in [
            "wss://ws.bitstamp.net/",
            "ws://127.0.0.1:9/",
            "ws://localhost:9/",
            "ws://[::1]:9/",
        ] {
            assert_eq!(StreamUrl::parse(text).unwrap().url().as_str(), text);
        }
        for (text, refused) in [
            ("s3cr3t", SourceUrlError::NotAUrl),
            ("ws://ws.bitstamp.net/s3cr3t", SourceUrlError::NotWss),
            ("https://ws.bitstamp.net/", SourceUrlError::NotWss),
            ("http://127.0.0.1:9/", SourceUrlError::NotWss),
        ] {
            assert_eq!(StreamUrl::parse(text).err(), Some(refused), "{text}");
        }
        assert_eq!(
            SourceUrlError::NotWss.to_string(),
            "it is not wss, nor ws on a loopback host"
        );
    }

    #[test]
    fn a_source_url_refuses_a_stream_s() {
        assert_eq!(
            SourceUrl::parse("wss://ws.bitstamp.net").err(),
            Some(SourceUrlError::NotHttps)
        );
    }

    #[test]
    fn a_stream_url_shows_its_host_alone() {
        let url = StreamUrl::parse("wss://user:s3cr3t@ws.bitstamp.net/k3y?token=s3cr3t").unwrap();

        assert_eq!(
            format!("{url:?}"),
            r#"StreamUrl { host: "ws.bitstamp.net", .. }"#
        );
    }

    #[test]
    fn a_source_url_shows_its_host_alone() {
        let url =
            SourceUrl::parse("https://user:s3cr3t@www.googleapis.com/k3y?token=s3cr3t").unwrap();

        assert_eq!(
            format!("{url:?}"),
            r#"SourceUrl { host: "www.googleapis.com", .. }"#
        );
    }
}
