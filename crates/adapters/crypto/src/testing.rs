//! Test support, behind the `testing` feature: fresh keys for the tests of the crates that wire
//! the adapter, never `.env.example`'s (BAR-15 plan, R12); tokens signed with any header and
//! claims, as a forger or a careless issuer would write them; and the fixed RSA key that signs
//! the tests' ID tokens, as Apple's and Google's keys sign theirs (BAR-16 plan S5); and
//! [`SoftAuthenticator`], a passkey's authenticator in software (BAR-95 plan S5).

#![allow(clippy::expect_used)] // test support: a key that cannot be drawn or signed with ends the test

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jsonwebtoken::jwk::{AlgorithmParameters, Jwk};
use jsonwebtoken::{Algorithm, EncodingKey};
use ring::hmac;
use ring::rand::{SecureRandom as _, SystemRandom};

use crate::PublishedKey;

mod soft_authenticator;

pub use soft_authenticator::SoftAuthenticator;

// The PKCS#8 v1 prefix of an Ed25519 private key (RFC 8410 §7): the 32 bytes of the key follow.
const PKCS8_V1_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// The signature RevenueCat sends with the notice `body`, made at `at` in Unix seconds with
/// `secret`, for the header of the webhook.
pub fn sign_notice(secret: &str, body: &[u8], at: i64) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut signed = format!("{at}.").into_bytes();
    signed.extend_from_slice(body);
    let mac = hmac::sign(&key, &signed);
    let hex: Vec<String> = mac.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    format!("t={at},v1={}", hex.concat())
}

/// The `kid` under which the tests' RSA key is published, and which its tokens name.
pub const ID_TOKEN_KID: &str = "test-rsa";

// Fixed RSA-2048 keys in PKCS#1 DER, never PEM, which the crate is built without (BAR-16 plan
// S5): ring cannot draw an RSA key, and drawing one in a debug build takes seconds. They sign
// tests' tokens alone; no deployed verifier holds a key it did not fetch from a provider.
const ID_TOKEN_KEY: &[u8] = include_bytes!("../tests/fixtures/id_token_key.der");
// A second key, which no ring holds: what a forger who knows the `kid` signs with.
const ANOTHER_ID_TOKEN_KEY: &[u8] = include_bytes!("../tests/fixtures/another_id_token_key.der");

/// The values of `API_ACCESS_TOKEN_KEYS`, `API_HMAC_KEY` and `API_RETENTION_KEY` for one test,
/// drawn from the system's random source, and the fixed RSA key of the tests' ID tokens.
pub struct TestKeys {
    /// One key, under the `kid` `test`, in PKCS#8 v1, as OpenSSL writes it.
    pub access_token_keys: String,
    /// 32 random bytes, in standard base64.
    pub hmac_key: String,
    /// 32 random bytes, in standard base64, drawn apart from `hmac_key`.
    pub retention_key: String,
    /// 32 random bytes, in standard base64, drawn apart from the other two.
    pub draft_key: String,
    signing_der: Vec<u8>,
}

impl TestKeys {
    /// New keys.
    pub fn generate() -> Self {
        let signing_der = ed25519_pkcs8_v1();
        Self {
            access_token_keys: format!("test:{}", STANDARD.encode(&signing_der)),
            hmac_key: STANDARD.encode(random_bytes::<32>()),
            retention_key: STANDARD.encode(random_bytes::<32>()),
            draft_key: STANDARD.encode(random_bytes::<32>()),
            signing_der,
        }
    }

    /// A token of `header` and `claims`, as given, signed with the access token key: a test
    /// writes any header and any claims a verifier must refuse.
    pub fn sign_claims(&self, header: &serde_json::Value, claims: &serde_json::Value) -> String {
        let key = EncodingKey::from_ed_der(&self.signing_der);
        signed(header, claims, &key, Algorithm::EdDSA)
    }

    /// The RSA key of the tests' ID tokens as a provider publishes it: RSA, for RS256
    /// signatures, under [`ID_TOKEN_KID`]. Its modulus and exponent come from the private key
    /// itself, so that no copy of them can drift from it.
    pub fn id_token_key(&self) -> PublishedKey {
        let jwk =
            Jwk::from_encoding_key(&EncodingKey::from_rsa_der(ID_TOKEN_KEY), Algorithm::RS256)
                .expect("the test key gives its public half");
        let (n, e) = match jwk.algorithm {
            AlgorithmParameters::RSA(rsa) => Some((rsa.n, rsa.e)),
            _ => None,
        }
        .expect("the test key is RSA");
        PublishedKey {
            kty: Some("RSA".into()),
            kid: Some(ID_TOKEN_KID.into()),
            alg: Some("RS256".into()),
            usage: Some("sig".into()),
            n: Some(n),
            e: Some(e),
        }
    }

    /// An ID token of `claims`, as given, signed with RS256 by the test key under
    /// [`ID_TOKEN_KID`], as Apple and Google sign theirs.
    pub fn sign_id_token(&self, claims: &serde_json::Value) -> String {
        self.sign_id_token_with_header(&id_token_header(), claims)
    }

    /// A token of `header` and `claims`, as given, signed with RS256 by the test key whatever the
    /// header says: a test changes the header alone and keeps a signature the key verifies.
    pub fn sign_id_token_with_header(
        &self,
        header: &serde_json::Value,
        claims: &serde_json::Value,
    ) -> String {
        let key = EncodingKey::from_rsa_der(ID_TOKEN_KEY);
        signed(header, claims, &key, Algorithm::RS256)
    }

    /// An ID token of `claims`, as given, under [`ID_TOKEN_KID`], signed with RS256 by another
    /// RSA key: what a forger who knows the `kid` would send.
    pub fn sign_id_token_with_another_key(&self, claims: &serde_json::Value) -> String {
        let key = EncodingKey::from_rsa_der(ANOTHER_ID_TOKEN_KEY);
        signed(&id_token_header(), claims, &key, Algorithm::RS256)
    }
}

/// The PKCS#8 v1 DER of a new Ed25519 key.
pub fn ed25519_pkcs8_v1() -> Vec<u8> {
    [PKCS8_V1_PREFIX.as_slice(), &random_bytes::<32>()].concat()
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .expect("the system's random source answers");
    bytes
}

// A provider's header: the verifier reads its `alg` and its `kid` alone.
fn id_token_header() -> serde_json::Value {
    serde_json::json!({ "alg": "RS256", "kid": ID_TOKEN_KID, "typ": "JWT" })
}

fn signed(
    header: &serde_json::Value,
    claims: &serde_json::Value,
    key: &EncodingKey,
    algorithm: Algorithm,
) -> String {
    let message = format!("{}.{}", encode_json(header), encode_json(claims));
    let signature =
        jsonwebtoken::crypto::sign(message.as_bytes(), key, algorithm).expect("the test key signs");
    format!("{message}.{signature}")
}

fn encode_json(value: &serde_json::Value) -> String {
    URL_SAFE_NO_PAD.encode(value.to_string())
}
