//! Test support, behind the `testing` feature: fresh keys for the tests of the crates that wire
//! the adapter, never `.env.example`'s (BAR-15 plan, R12), and tokens signed with any header and
//! claims, as a forger or a careless issuer would write them.

#![allow(clippy::expect_used)] // test support: a key that cannot be drawn or signed with ends the test

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey};
use ring::rand::{SecureRandom as _, SystemRandom};

// The PKCS#8 v1 prefix of an Ed25519 private key (RFC 8410 §7): the 32 bytes of the key follow.
const PKCS8_V1_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// The values of `API_ACCESS_TOKEN_KEYS` and `API_HMAC_KEY` for one test, drawn from the system's
/// random source.
pub struct TestKeys {
    /// One key, under the `kid` `test`, in PKCS#8 v1, as OpenSSL writes it.
    pub access_token_keys: String,
    /// 32 random bytes, in standard base64.
    pub hmac_key: String,
    signing_der: Vec<u8>,
}

impl TestKeys {
    /// New keys.
    pub fn generate() -> Self {
        let signing_der = ed25519_pkcs8_v1();
        Self {
            access_token_keys: format!("test:{}", STANDARD.encode(&signing_der)),
            hmac_key: STANDARD.encode(random_bytes::<32>()),
            signing_der,
        }
    }

    /// A token of `header` and `claims`, as given, signed with the access token key: a test
    /// writes any header and any claims a verifier must refuse.
    pub fn sign_claims(&self, header: &serde_json::Value, claims: &serde_json::Value) -> String {
        let message = format!("{}.{}", encode_json(header), encode_json(claims));
        let signature = jsonwebtoken::crypto::sign(
            message.as_bytes(),
            &EncodingKey::from_ed_der(&self.signing_der),
            Algorithm::EdDSA,
        )
        .expect("the test key signs");
        format!("{message}.{signature}")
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

fn encode_json(value: &serde_json::Value) -> String {
    URL_SAFE_NO_PAD.encode(value.to_string())
}
