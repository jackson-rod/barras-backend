//! A passkey's authenticator in software (BAR-95 plan S5): one credential under a P-256 key, which
//! it attests with `none` and flags as backed up, as a platform's synced passkey is, and with which
//! it signs a sign-in's challenge. It answers whatever it is asked, as the platform would hand the
//! server its answer: refusing one is the verifier's work.

#![allow(clippy::expect_used)] // test support: a key that cannot be drawn or signed with ends the test

use barras_identity::domain::passkey::{
    CredentialId, PasskeyOptions, RegistrationAnswer, SignInAnswer,
};
use barras_kernel::UserId;
use ring::digest::{SHA256, digest};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair as _};
use serde_json::{Value, json};

use super::random_bytes;

// The flags of the authenticator data (WebAuthn §6.1): the user was present and verified, the
// credential may be and is backed up; the registration's carries the attested credential.
const USER_PRESENT: u8 = 0x01;
const USER_VERIFIED: u8 = 0x04;
const BACKUP_ELIGIBLE: u8 = 0x08;
const BACKED_UP: u8 = 0x10;
const ATTESTED_CREDENTIAL: u8 = 0x40;
const SIGN_IN_FLAGS: u8 = USER_PRESENT | USER_VERIFIED | BACKUP_ELIGIBLE | BACKED_UP;

/// One credential for one relying party, its key in PKCS#8.
#[derive(Clone)]
pub struct SoftAuthenticator {
    relying_party: String,
    credential_id: Vec<u8>,
    key: Vec<u8>,
}

impl SoftAuthenticator {
    /// A credential of 16 random bytes under a new key, for `relying_party`.
    pub fn new(relying_party: &str) -> Self {
        let key =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new())
                .expect("the system's random source draws a P-256 key");
        Self::from_key(relying_party, key.as_ref(), &random_bytes::<16>())
    }

    /// The credential `credential_id` under the P-256 key `pkcs8`, as a test that keeps a record
    /// made once signs in with it again.
    pub fn from_key(relying_party: &str, pkcs8: &[u8], credential_id: &[u8]) -> Self {
        Self {
            relying_party: relying_party.to_owned(),
            credential_id: credential_id.to_vec(),
            key: pkcs8.to_vec(),
        }
    }

    pub fn credential_id(&self) -> CredentialId {
        CredentialId::new(self.credential_id.clone()).expect("a credential id of 1 to 1023 bytes")
    }

    /// The same credential under another key: what one who knows its id alone signs with.
    pub fn with_another_key(&self) -> Self {
        let other = Self::new(&self.relying_party);
        Self::from_key(&self.relying_party, &other.key, &self.credential_id)
    }

    /// The same credential and key, scoped to another relying party.
    pub fn for_relying_party(&self, relying_party: &str) -> Self {
        Self::from_key(relying_party, &self.key, &self.credential_id)
    }

    /// The answer to a registration's `options`, from a client at `origin`.
    pub fn register(&self, options: &PasskeyOptions, origin: &str) -> RegistrationAnswer {
        let client_data = client_data("webauthn.create", options, origin);
        let mut authenticator_data =
            self.authenticator_data(SIGN_IN_FLAGS | ATTESTED_CREDENTIAL, 0);
        authenticator_data.extend([0; 16]); // no AAGUID, as with `none`
        let length = u16::try_from(self.credential_id.len()).expect("a credential id under 64 KiB");
        authenticator_data.extend(length.to_be_bytes());
        authenticator_data.extend(&self.credential_id);
        authenticator_data.extend(self.cose_key());
        let mut attestation_object = Vec::new();
        map(3, &mut attestation_object);
        text("fmt", &mut attestation_object);
        text("none", &mut attestation_object);
        text("attStmt", &mut attestation_object);
        map(0, &mut attestation_object);
        text("authData", &mut attestation_object);
        bytes(&authenticator_data, &mut attestation_object);
        RegistrationAnswer {
            credential_id: self.credential_id(),
            client_data,
            attestation_object,
        }
    }

    /// The answer to a sign-in's `options` for `user`, from a client at `origin`, its signature
    /// counter at `counter`.
    pub fn sign_in(
        &self,
        options: &PasskeyOptions,
        origin: &str,
        user: UserId,
        counter: u32,
    ) -> SignInAnswer {
        let client_data = client_data("webauthn.get", options, origin);
        let authenticator_data = self.authenticator_data(SIGN_IN_FLAGS, counter);
        let mut signed = authenticator_data.clone();
        signed.extend(digest(&SHA256, &client_data).as_ref());
        let signature = self
            .key_pair()
            .sign(&SystemRandom::new(), &signed)
            .expect("a P-256 key signs")
            .as_ref()
            .to_vec();
        SignInAnswer {
            credential_id: self.credential_id(),
            client_data,
            authenticator_data,
            signature,
            user_handle: user,
        }
    }

    fn key_pair(&self) -> EcdsaKeyPair {
        EcdsaKeyPair::from_pkcs8(
            &ECDSA_P256_SHA256_ASN1_SIGNING,
            &self.key,
            &SystemRandom::new(),
        )
        .expect("a P-256 key in PKCS#8")
    }

    fn authenticator_data(&self, flags: u8, counter: u32) -> Vec<u8> {
        let mut data = digest(&SHA256, self.relying_party.as_bytes())
            .as_ref()
            .to_vec();
        data.push(flags);
        data.extend(counter.to_be_bytes());
        data
    }

    // The public key as COSE writes an ES256 key (RFC 9053 §7.1.1): the two coordinates of the
    // uncompressed point, whose first byte only says it is uncompressed.
    fn cose_key(&self) -> Vec<u8> {
        let key_pair = self.key_pair();
        let point = key_pair.public_key().as_ref();
        let mut key = Vec::new();
        map(5, &mut key);
        for (label, value) in [(1, 2), (3, -7), (-1, 1)] {
            integer(label, &mut key);
            integer(value, &mut key);
        }
        integer(-2, &mut key);
        bytes(&point[1..33], &mut key);
        integer(-3, &mut key);
        bytes(&point[33..65], &mut key);
        key
    }
}

// The client data a platform writes: the ceremony, the options' challenge as given, the origin.
fn client_data(ceremony: &str, options: &PasskeyOptions, origin: &str) -> Vec<u8> {
    let options: Value =
        serde_json::from_str(options.as_str()).expect("the options the verifier wrote are JSON");
    let challenge = options["challenge"]
        .as_str()
        .expect("the options carry a challenge");
    json!({
        "type": ceremony,
        "challenge": challenge,
        "origin": origin,
        "crossOrigin": false,
    })
    .to_string()
    .into_bytes()
}

// The few shapes of CBOR (RFC 8949) an attestation object and a COSE key take, written by hand.
fn head(major: u8, value: u64, out: &mut Vec<u8>) {
    let major = major << 5;
    match (u8::try_from(value), u16::try_from(value)) {
        (Ok(small), _) if small < 24 => out.push(major | small),
        (Ok(byte), _) => out.extend([major | 24, byte]),
        (_, Ok(short)) => {
            out.push(major | 25);
            out.extend(short.to_be_bytes());
        }
        _ => {
            out.push(major | 27);
            out.extend(value.to_be_bytes());
        }
    }
}

fn integer(value: i64, out: &mut Vec<u8>) {
    match u64::try_from(value) {
        Ok(positive) => head(0, positive, out),
        Err(_) => head(1, value.unsigned_abs() - 1, out),
    }
}

fn bytes(value: &[u8], out: &mut Vec<u8>) {
    head(2, value.len() as u64, out);
    out.extend(value);
}

fn text(value: &str, out: &mut Vec<u8>) {
    head(3, value.len() as u64, out);
    out.extend(value.as_bytes());
}

fn map(entries: u64, out: &mut Vec<u8>) {
    head(5, entries, out);
}
