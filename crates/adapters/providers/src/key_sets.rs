//! The key sets of Apple and Google (BAR-14 spec §3.6; BAR-16 plan, task 4): the public keys that
//! sign each provider's ID tokens, published as a JSON Web Key Set (RFC 7517 §5) at a URL the
//! composition root gives. Two providers of the template, `apple_keys` and `google_keys`.
//!
//! This adapter reads each set as published and decides nothing about its keys: which of them a
//! token may be verified with is the crypto adapter's decision (BAR-16 plan R8).

use std::fmt;

use serde::Deserialize;
use thiserror::Error;
use url::Url;

use crate::client::is_allowed_origin;
use crate::{
    Attribution, BuildError, ClientSettings, ProviderClient, ProviderError, ProviderMetrics,
    UserAgent,
};

/// One provider's key set: its name, which labels its metrics, and its attribution.
struct Publisher {
    name: &'static str,
    attribution: Attribution,
}

const APPLE: Publisher = Publisher {
    name: "apple_keys",
    attribution: Attribution {
        source: "Apple",
        text: "The public keys that sign Sign in with Apple's ID tokens, published by Apple.",
        link: "https://developer.apple.com/documentation/signinwithapplerestapi/fetch-apple%27s-public-key-for-verifying-token-signature",
    },
};

const GOOGLE: Publisher = Publisher {
    name: "google_keys",
    attribution: Attribution {
        source: "Google",
        text: "The public keys that sign Google's ID tokens, published by Google.",
        link: "https://developers.google.com/identity/openid-connect/openid-connect",
    },
};

/// The URL of a key set, whole: an `https` URL, or an `http` one on a loopback host, as a recorded
/// source's, the rule of every provider's URL (ADR-0035). The configuration reads it at start, so
/// that a URL the source would refuse stops the binary, named. It shows its host alone.
#[derive(Clone)]
pub struct KeySetUrl(Url);

/// Why a text is not the URL of a key set. The sentence never quotes the text.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum KeySetUrlError {
    /// Not a URL.
    #[error("it is not a URL")]
    NotAUrl,
    /// A URL that is not `https`, nor `http` on a loopback host.
    #[error("it is not https, nor http on a loopback host")]
    NotHttps,
}

impl KeySetUrl {
    /// Reads `text` as the URL of a key set.
    pub fn parse(text: &str) -> Result<Self, KeySetUrlError> {
        let url = Url::parse(text).map_err(|_| KeySetUrlError::NotAUrl)?;
        if is_allowed_origin(&url) {
            Ok(Self(url))
        } else {
            Err(KeySetUrlError::NotHttps)
        }
    }

    /// The URL, as [`KeySetSource::apple`] and [`KeySetSource::google`] take it.
    pub fn url(&self) -> &Url {
        &self.0
    }
}

/// Names the host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for KeySetUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeySetUrl")
            .field("host", &self.0.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

/// A provider that reads one key set, Apple's or Google's, from its URL.
pub struct KeySetSource {
    client: ProviderClient,
    publisher: &'static Publisher,
    set: Url,
}

impl KeySetSource {
    /// The source of Apple's key set at `set`, its whole URL, as
    /// `https://appleid.apple.com/auth/keys`: an `https` URL, or an `http` one on a loopback host;
    /// its requests name `user_agent`.
    pub fn apple(
        set: &Url,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        Self::new(&APPLE, set, user_agent, settings, metrics)
    }

    /// The source of Google's key set at `set`, its whole URL, as
    /// `https://www.googleapis.com/oauth2/v3/certs`: an `https` URL, or an `http` one on a
    /// loopback host; its requests name `user_agent`.
    pub fn google(
        set: &Url,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        Self::new(&GOOGLE, set, user_agent, settings, metrics)
    }

    fn new(
        publisher: &'static Publisher,
        set: &Url,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        // The URL is the set's own, used as given: each provider publishes its set at a fixed
        // address, which the configuration names whole.
        if !is_allowed_origin(set) {
            return Err(BuildError::BaseUrl {
                provider: publisher.name,
            });
        }
        Ok(Self {
            client: ProviderClient::new(publisher.name, user_agent, settings, metrics)?,
            publisher,
            set: set.clone(),
        })
    }

    /// What Barras would show beside the provider's data. Nothing of a key set is ever shown; the
    /// template asks every provider to declare its source all the same (ADR-0012).
    pub fn attribution(&self) -> Attribution {
        self.publisher.attribution
    }

    /// Reads the key set, every key as published.
    pub async fn fetch(&self) -> Result<PublishedKeys, ProviderError> {
        self.client.get_json(&self.set).await
    }
}

/// Names the provider and the source's host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for KeySetSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeySetSource")
            .field("provider", &self.publisher.name)
            .field("host", &self.set.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

/// A key set as its provider publishes it: `{ "keys": [...] }`. A body of another shape is not a
/// key set, and its fetch fails with `PROVIDER_UNEXPECTED_RESPONSE`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PublishedKeys {
    /// Its keys, in the provider's order, every one of them, whatever its kind.
    pub keys: Vec<JsonWebKey>,
}

/// One key of a set (RFC 7517 §4, RFC 7518 §6.3), its members that an RSA signing key holds.
///
/// Each member is read as given, and is absent when the key lacks it, so that a key of another
/// kind comes through beside the RSA ones rather than failing the set: the verifier skips the keys
/// it cannot use (BAR-16 plan R8). Any other member is ignored. A member here whose value is not a
/// string fails the set, since RFC 7517 makes each of them a string.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct JsonWebKey {
    /// Its key type, `kty`, as `RSA`.
    pub kty: Option<String>,
    /// Its id, `kid`, which a token's header names.
    pub kid: Option<String>,
    /// The algorithm it is meant for, `alg`, as `RS256`.
    pub alg: Option<String>,
    /// What it is meant for, `use`, as `sig`: renamed, since `use` is a keyword of Rust.
    #[serde(rename = "use")]
    pub usage: Option<String>,
    /// An RSA key's modulus, `n`, in base64url.
    pub n: Option<String>,
    /// An RSA key's exponent, `e`, in base64url.
    pub e: Option<String>,
}
