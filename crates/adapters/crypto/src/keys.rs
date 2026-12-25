//! The keys of `API_ACCESS_TOKEN_KEYS` and `API_HMAC_KEY` (BAR-14 spec §3.4, §5), read once at
//! start.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey};
use ring::digest::{SHA256, digest};
use ring::hmac;
use ring::signature::{Ed25519KeyPair, KeyPair as _};

/// Why a key's variable was refused. No variant carries the text it was read from, a `kid`
/// included: the value is a secret, and the start-up line names the variable alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeysProblem {
    /// An entry is not `<kid>:<key>`, or its `kid` is not 1 to 64 characters of
    /// `A-Z a-z 0-9 . _ -`.
    #[error("an entry is not <kid>:<base64 of the PKCS#8 DER of an Ed25519 key>")]
    Malformed,
    /// Two entries share a `kid`.
    #[error("two keys share a kid")]
    DuplicateKid,
    /// A key is not standard base64 with its padding.
    #[error("a key is not standard base64")]
    NotBase64,
    /// A key is not the PKCS#8 DER of an Ed25519 key.
    #[error("a key is not the PKCS#8 DER of an Ed25519 key")]
    NotAnEd25519Key,
    /// A key could not sign a probe that its public key verifies.
    #[error("a key could not sign and verify a probe")]
    Unusable,
    /// The HMAC key is not 32 bytes.
    #[error("the key is not 32 bytes")]
    WrongLength,
}

/// One signing key of `API_ACCESS_TOKEN_KEYS`. No `Debug`: it holds the private key.
pub(crate) struct AccessTokenKey {
    pub(crate) kid: String,
    pub(crate) encoding: EncodingKey,
    pub(crate) decoding: DecodingKey,
    fingerprint: [u8; 32],
}

// What the round trip of `parse` signs.
const PROBE: &[u8] = b"barras access token key probe";

impl AccessTokenKey {
    fn parse(entry: &str) -> Result<Self, KeysProblem> {
        let (kid, encoded) = entry.split_once(':').ok_or(KeysProblem::Malformed)?;
        if !is_kid(kid) {
            return Err(KeysProblem::Malformed);
        }
        let der = STANDARD
            .decode(encoded)
            .map_err(|_| KeysProblem::NotBase64)?;
        // ring reads PKCS#8 v1, which OpenSSL and OpenTofu write, and v2, and gives the public
        // key, which jsonwebtoken cannot derive itself (BAR-15 plan, R5).
        let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(&der)
            .map_err(|_| KeysProblem::NotAnEd25519Key)?;
        let public = pair.public_key().as_ref();
        let key = Self {
            kid: kid.to_owned(),
            encoding: EncodingKey::from_ed_der(&der),
            decoding: DecodingKey::from_ed_der(public),
            fingerprint: sha256(public),
        };
        key.probe()?;
        Ok(key)
    }

    // jsonwebtoken reads the private key with another library than ring, so a document that ring
    // accepts may still fail to sign: a key that cannot sign stops the start, not a sign-in.
    fn probe(&self) -> Result<(), KeysProblem> {
        let signature = jsonwebtoken::crypto::sign(PROBE, &self.encoding, Algorithm::EdDSA)
            .map_err(|_| KeysProblem::Unusable)?;
        match jsonwebtoken::crypto::verify(&signature, PROBE, &self.decoding, Algorithm::EdDSA) {
            Ok(true) => Ok(()),
            Ok(false) | Err(_) => Err(KeysProblem::Unusable),
        }
    }
}

fn is_kid(kid: &str) -> bool {
    (1..=64).contains(&kid.len())
        && kid
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// The keys of `API_ACCESS_TOKEN_KEYS`: a list, separated by commas, of
/// `<kid>:<base64 of the PKCS#8 DER of an Ed25519 key>`. The first signs; every one verifies
/// (BAR-14 spec §3.4). No `Debug`: it holds the private keys.
pub struct AccessTokenKeys {
    signing: AccessTokenKey,
    others: Vec<AccessTokenKey>,
}

impl AccessTokenKeys {
    /// Reads the variable's value. Each key must sign a probe that its public key verifies.
    ///
    /// # Errors
    ///
    /// Any entry that is not a usable Ed25519 key under a `kid` of its own, an empty one
    /// included.
    pub fn parse(text: &str) -> Result<Self, KeysProblem> {
        let mut entries = text.split(',');
        let signing = AccessTokenKey::parse(entries.next().unwrap_or_default())?;
        let mut others: Vec<AccessTokenKey> = Vec::new();
        for entry in entries {
            let key = AccessTokenKey::parse(entry)?;
            if key.kid == signing.kid || others.iter().any(|other| other.kid == key.kid) {
                return Err(KeysProblem::DuplicateKid);
            }
            others.push(key);
        }
        Ok(Self { signing, others })
    }

    /// The SHA-256 of each key's public key, in the variable's order: the same key gives the
    /// same fingerprint however its PKCS#8 document is written, v1 or v2.
    pub fn fingerprints(&self) -> impl Iterator<Item = [u8; 32]> + '_ {
        self.all().map(|key| key.fingerprint)
    }

    pub(crate) fn signing(&self) -> &AccessTokenKey {
        &self.signing
    }

    pub(crate) fn find(&self, kid: &str) -> Option<&AccessTokenKey> {
        self.all().find(|key| key.kid == kid)
    }

    fn all(&self) -> impl Iterator<Item = &AccessTokenKey> {
        std::iter::once(&self.signing).chain(&self.others)
    }
}

/// The key of `API_HMAC_KEY`, of `API_RETENTION_KEY` or of `API_DRAFT_KEY`: 32 bytes in standard
/// base64 (BAR-14 spec §5; BAR-112 plan S9; BAR-49 plan R3). No `Debug`: it is a secret.
pub struct HmacKey {
    pub(crate) key: hmac::Key,
    fingerprint: [u8; 32],
}

impl HmacKey {
    /// Reads the variable's value.
    ///
    /// # Errors
    ///
    /// A value that is not standard base64 with its padding, or not of 32 bytes.
    pub fn parse(text: &str) -> Result<Self, KeysProblem> {
        let bytes = STANDARD.decode(text).map_err(|_| KeysProblem::NotBase64)?;
        let bytes: [u8; 32] = bytes.try_into().map_err(|_| KeysProblem::WrongLength)?;
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, &bytes),
            fingerprint: sha256(&bytes),
        })
    }

    /// The SHA-256 of the key, which the configuration compares with `.env.example`'s.
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }
}

/// The SHA-256 of `bytes`.
pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    array(digest(&SHA256, bytes).as_ref())
}

/// The 32 bytes of a SHA-256 output, a digest's or an HMAC's.
pub(crate) fn array(output: &[u8]) -> [u8; 32] {
    let mut bytes = [0; 32];
    // SHA-256 gives 32 bytes, so the lengths always match and the copy never panics.
    bytes.copy_from_slice(output);
    bytes
}
