//! `IdTokens`: the ID tokens of Apple and Google, verified against the keys each publishes
//! (BAR-16 plan S2 to S4, R6 to R8).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};

use barras_identity::domain::digests::NonceDigest;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::id_token::IdToken;
use barras_identity::domain::provider::Provider;
use barras_identity::domain::provider_identity::ProviderIdentity;
use barras_identity::ports::IdTokenVerifier;
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use time::{Duration, OffsetDateTime};

/// How long past its `exp` a token still passes: the leeway jsonwebtoken gives by default, which
/// the spike saw it apply (BAR-16 plan S2).
const LEEWAY: Duration = Duration::seconds(60);
const APPLE_ISSUERS: [&str; 1] = ["https://appleid.apple.com"];
// Google writes either form (BAR-16 plan S3).
const GOOGLE_ISSUERS: [&str; 2] = ["https://accounts.google.com", "accounts.google.com"];

/// A key as a provider publishes it in its key set: the members a verifier reads, each as given.
/// Its `Debug` names the key, never its modulus or exponent.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PublishedKey {
    pub kty: Option<String>,
    pub kid: Option<String>,
    pub alg: Option<String>,
    /// The member `use`.
    pub usage: Option<String>,
    pub n: Option<String>,
    pub e: Option<String>,
}

impl PublishedKey {
    /// The key's `kid` and the key itself, when it is one this verifier can use: an RSA key for
    /// RS256 signatures, whole (BAR-16 plan R8).
    fn usable(self) -> Option<(String, DecodingKey)> {
        let rsa = self.kty.as_deref() == Some("RSA");
        let rs256 = self.alg.as_deref().is_none_or(|alg| alg == "RS256");
        let signs = self.usage.as_deref().is_none_or(|usage| usage == "sig");
        if !(rsa && rs256 && signs) {
            return None;
        }
        let key = DecodingKey::from_rsa_components(self.n.as_deref()?, self.e.as_deref()?).ok()?;
        Some((self.kid?, key))
    }
}

impl fmt::Debug for PublishedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PublishedKey")
            .field("kty", &self.kty)
            .field("kid", &self.kid)
            .field("alg", &self.alg)
            .field("usage", &self.usage)
            .finish_non_exhaustive()
    }
}

/// A key set in which no key is one the verifier can use: a failed fetch, which leaves the ring
/// the provider had (BAR-16 plan R7, R8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the key set holds no RSA key for RS256 signatures")]
pub struct NoUsableKey;

/// Told that a token names a key its provider's ring lacks: the provider may have rotated its
/// keys since the last fetch, so the refresher fetches again (BAR-16 plan R7). It is called on a
/// request's path, so it returns at once.
pub trait KeyMissing: Send + Sync {
    fn key_missing(&self, provider: Provider);
}

/// Verifies Apple's and Google's ID tokens with the keys last loaded for each. No `Debug`: a
/// ring is of no use in a log.
pub struct IdTokens {
    apple: ProviderKeys,
    google: ProviderKeys,
    key_missing: Arc<dyn KeyMissing>,
}

/// One provider's keys by `kid`, and the checks of its tokens. A ring is empty until its first
/// load, and never after: a set with no usable key is refused, not loaded.
struct ProviderKeys {
    ring: RwLock<Arc<HashMap<String, DecodingKey>>>,
    validation: Validation,
}

impl ProviderKeys {
    fn new(issuers: &[&str], audiences: &[String]) -> Self {
        let mut validation = Validation::new(Algorithm::RS256);
        // The expiry is judged at the `now` the caller gives, with `LEEWAY`, not at the system's
        // clock.
        validation.validate_exp = false;
        // No check reads it while both time checks are off; set so that turning one on never brings
        // the library's default of 60 seconds on top of `LEEWAY`.
        validation.leeway = 0;
        validation.set_issuer(issuers);
        validation.set_audience(audiences);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        Self {
            ring: RwLock::new(Arc::default()),
            validation,
        }
    }

    // A ring is replaced whole and never changed in place, so one a writer's panic left behind is
    // still whole.
    fn ring(&self) -> Arc<HashMap<String, DecodingKey>> {
        Arc::clone(&self.ring.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn replace(&self, ring: HashMap<String, DecodingKey>) {
        *self.ring.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(ring);
    }
}

impl IdTokens {
    /// A verifier with no key loaded, which answers `SIGN_IN_UNAVAILABLE` for a provider until
    /// its first set is. Each provider's tokens must name one of its audiences, the app's ids at
    /// that provider.
    pub fn new(
        apple_audiences: &[String],
        google_audiences: &[String],
        key_missing: Arc<dyn KeyMissing>,
    ) -> Self {
        Self {
            apple: ProviderKeys::new(&APPLE_ISSUERS, apple_audiences),
            google: ProviderKeys::new(&GOOGLE_ISSUERS, google_audiences),
            key_missing,
        }
    }

    /// Replaces the provider's ring with the usable keys of `keys`, skipping the others, and
    /// answers how many it holds. A set with none leaves the ring as it was (BAR-16 plan R7, R8).
    pub fn load(
        &self,
        provider: Provider,
        keys: impl IntoIterator<Item = PublishedKey>,
    ) -> Result<usize, NoUsableKey> {
        let ring: HashMap<_, _> = keys.into_iter().filter_map(PublishedKey::usable).collect();
        if ring.is_empty() {
            return Err(NoUsableKey);
        }
        let count = ring.len();
        self.keys_of(provider).replace(ring);
        Ok(count)
    }

    const fn keys_of(&self, provider: Provider) -> &ProviderKeys {
        match provider {
            Provider::Apple => &self.apple,
            Provider::Google => &self.google,
        }
    }
}

impl IdTokenVerifier for IdTokens {
    fn verify(
        &self,
        provider: Provider,
        token: &IdToken,
        nonce: &NonceDigest,
        now: OffsetDateTime,
    ) -> Result<ProviderIdentity, IdentityError> {
        let keys = self.keys_of(provider);
        // Taken out of the lock, so that no verification holds it and a `KeyMissing` that loads
        // a set at once finds it free.
        let ring = keys.ring();
        if ring.is_empty() {
            return Err(IdentityError::SignInUnavailable(
                "no key set of the provider has loaded yet".into(),
            ));
        }
        let header = jsonwebtoken::decode_header(token.as_str())
            .map_err(|_| IdentityError::IdTokenInvalid)?;
        // Checked before the key is looked for, so that a token of another algorithm never sends
        // the refresher to fetch.
        if header.alg != Algorithm::RS256 {
            return Err(IdentityError::IdTokenInvalid);
        }
        let kid = header.kid.ok_or(IdentityError::IdTokenInvalid)?;
        let Some(key) = ring.get(&kid) else {
            self.key_missing.key_missing(provider);
            return Err(IdentityError::IdTokenInvalid);
        };
        // jsonwebtoken's error is dropped: it can quote a claim.
        let claims = jsonwebtoken::decode::<Claims>(token.as_str(), key, &keys.validation)
            .map_err(|_| IdentityError::IdTokenInvalid)?
            .claims;
        claims.into_identity(provider, nonce, now)
    }
}

/// The claims an ID token must carry, and those read from it (BAR-16 plan S2, S4). Each has one
/// type: a token whose claim has another fails to deserialize, so it is refused. No `Debug`: it
/// holds a person's email.
#[derive(Deserialize)]
struct Claims {
    sub: String,
    exp: i64,
    nonce: String,
    // jsonwebtoken has judged the issuer and the audience; each is typed one string so that a
    // list, which its check lets through when any member is accepted, is refused.
    #[serde(rename = "iss")]
    _issuer: String,
    #[serde(rename = "aud")]
    _audience: String,
    email: Option<String>,
    email_verified: Option<EmailVerified>,
    hd: Option<String>,
}

/// `email_verified`, which Apple may write as text.
#[derive(Deserialize)]
#[serde(untagged)]
enum EmailVerified {
    Flag(bool),
    Text(String),
}

impl EmailVerified {
    fn is_true(&self) -> bool {
        match self {
            Self::Flag(flag) => *flag,
            Self::Text(text) => text == "true",
        }
    }
}

impl Claims {
    fn into_identity(
        self,
        provider: Provider,
        nonce: &NonceDigest,
        now: OffsetDateTime,
    ) -> Result<ProviderIdentity, IdentityError> {
        let expires_at = OffsetDateTime::from_unix_timestamp(self.exp)
            .map_err(|_| IdentityError::IdTokenInvalid)?;
        // A difference rather than `expires_at + LEEWAY`, which would overflow at the end of the
        // calendar. An empty subject would name no one, and every such token would share it.
        if now - expires_at > LEEWAY || self.nonce != nonce.to_hex() || self.sub.is_empty() {
            return Err(IdentityError::IdTokenInvalid);
        }
        Ok(ProviderIdentity {
            provider,
            subject: self.sub,
            email: self.email,
            email_verified: self
                .email_verified
                .is_some_and(|verified| verified.is_true()),
            hosted_domain: self.hd,
        })
    }
}
