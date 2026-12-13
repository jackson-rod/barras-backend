use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair as _};

use crate::keys::sha256;
use crate::testing::ed25519_pkcs8_v1;
use crate::{AccessTokenKeys, HmacKey, KeysProblem};

// `openssl genpkey -algorithm ed25519 -outform DER | base64`: PKCS#8 v1, as OpenSSL and OpenTofu
// write it. A key of this test alone, which nothing else trusts.
const OPENSSL_V1: &str = "MC4CAQAwBQYDK2VwBCIEIIC/8LK/HVmjHU5e43z1STfAfYA3WAoPbq5xPboS3T7p";

// `openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:512 -outform DER | base64`.
const RSA_512: &str = concat!(
    "MIIBVQIBADANBgkqhkiG9w0BAQEFAASCAT8wggE7AgEAAkEAse4657xKhVWcstj6dkKN1YZg7e3M40xm3SLPm18ZQT",
    "fsuCHySec/j1ITYtavQFhyj3Ek+20gAXTpsI3RCZwqyQIDAQABAkBc2KlYP0LLrM7l7J9VkokcgNCXl10wxq9ueTnI",
    "I6m0A7E38fu+P1eKsFB90q7l/IDxK0epCMpO+BMJkIqVWkoBAiEA6As6Xe+SFGWwH/2PpmsvMtt2j/kbAeb/lB97n9",
    "OA4WECIQDETNKXc0RukJBOKujEhuyAgLMGwt4beFuJvtuDxAf6aQIhAKynJg+c4OlyXCEBbnAaEm1Z5Bbt981rjkEt",
    "R7O9EIkhAiEAkC7BK97Nb8ydQd0AlYFo60YcuSWe0FyKF9XpFJKDLakCIHKo8x7cgyZ3fjTGqF1pOSwQocGmdGCUO4",
    "lvudxhcuTN",
);

fn ring_v2() -> Vec<u8> {
    let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("ring draws a key");
    document.as_ref().to_vec()
}

fn entry(kid: &str, der: &[u8]) -> String {
    format!("{kid}:{}", STANDARD.encode(der))
}

fn problem(text: &str) -> Option<KeysProblem> {
    AccessTokenKeys::parse(text).err()
}

#[test]
fn an_openssl_v1_key_loads_and_signs() {
    let keys = AccessTokenKeys::parse(&format!("a:{OPENSSL_V1}"));

    assert!(keys.is_ok(), "the probe signs and verifies with it");
}

#[test]
fn a_ring_v2_key_loads_and_signs() {
    let keys = AccessTokenKeys::parse(&entry("a", &ring_v2()));

    assert!(keys.is_ok(), "the probe signs and verifies with it");
}

#[test]
fn the_first_key_signs_and_each_key_is_found_by_its_kid() {
    let keys = AccessTokenKeys::parse(&format!(
        "{},{},{}",
        entry("new", &ed25519_pkcs8_v1()),
        entry("old", &ring_v2()),
        entry("older", &ed25519_pkcs8_v1()),
    ));

    let keys = keys.expect("keys");
    let kids =
        ["new", "old", "older", "none"].map(|kid| keys.find(kid).map(|key| key.kid.as_str()));
    assert_eq!(keys.signing().kid, "new");
    assert_eq!(kids, [Some("new"), Some("old"), Some("older"), None]);
}

#[test]
fn a_fingerprint_is_the_sha256_of_the_public_key_whatever_the_document() {
    let v2 = ring_v2();
    let pair = Ed25519KeyPair::from_pkcs8(&v2).expect("an Ed25519 key");
    let public = sha256(pair.public_key().as_ref());

    let keys =
        AccessTokenKeys::parse(&format!("a:{OPENSSL_V1},{}", entry("b", &v2))).expect("keys");

    let fingerprints = keys.fingerprints().collect::<Vec<_>>();
    assert_eq!(fingerprints.len(), 2);
    assert_eq!(fingerprints.get(1), Some(&public));
}

#[test]
fn the_same_key_in_v1_and_v2_has_one_fingerprint() {
    // OPENSSL_V1's key in a PKCS#8 v2 document, which carries the public key too (RFC 8410 §7).
    let v1 = STANDARD.decode(OPENSSL_V1).expect("base64");
    let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(&v1).expect("an Ed25519 key");
    let v2 = [
        &[
            0x30, 0x51, 0x02, 0x01, 0x01, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70,
        ][..],
        &v1[12..],
        &[0x81, 0x21, 0x00],
        pair.public_key().as_ref(),
    ]
    .concat();
    let fingerprint = |text: &str| {
        let keys = AccessTokenKeys::parse(text).expect("a key");
        keys.fingerprints().next()
    };

    assert_eq!(
        fingerprint(&entry("a", &v2)),
        fingerprint(&format!("a:{OPENSSL_V1}"))
    );
    assert!(
        Ed25519KeyPair::from_pkcs8(&v2).is_ok(),
        "the document is v2"
    );
}

#[test]
fn an_entry_without_a_kid_or_a_key_is_malformed() {
    let key = STANDARD.encode(ed25519_pkcs8_v1());

    assert_eq!(problem(""), Some(KeysProblem::Malformed));
    assert_eq!(problem(&key), Some(KeysProblem::Malformed));
    assert_eq!(problem(&format!(":{key}")), Some(KeysProblem::Malformed));
    assert_eq!(problem(&format!("a:{key},")), Some(KeysProblem::Malformed));
    assert_eq!(
        problem(&format!("a:{key}, b:{key}")),
        Some(KeysProblem::Malformed)
    );
    assert_eq!(problem(&format!("a b:{key}")), Some(KeysProblem::Malformed));
    assert_eq!(
        problem(&format!("{}:{key}", "k".repeat(65))),
        Some(KeysProblem::Malformed)
    );
}

#[test]
fn a_kid_takes_letters_digits_dots_underscores_and_hyphens_up_to_64() {
    let kid = format!("{}Az09._-", "k".repeat(57));

    assert!(AccessTokenKeys::parse(&entry(&kid, &ed25519_pkcs8_v1())).is_ok());
}

#[test]
fn a_kid_used_twice_is_refused() {
    let first = entry("a", &ed25519_pkcs8_v1());
    let second = entry("b", &ed25519_pkcs8_v1());

    assert_eq!(
        problem(&format!("{first},{first}")),
        Some(KeysProblem::DuplicateKid)
    );
    assert_eq!(
        problem(&format!("{first},{second},{second}")),
        Some(KeysProblem::DuplicateKid)
    );
}

#[test]
fn a_key_that_is_not_base64_is_refused() {
    assert_eq!(problem("a:not base64!"), Some(KeysProblem::NotBase64));
    // Standard base64 alone, with its padding: not base64url, not unpadded.
    let url_safe = OPENSSL_V1.replace('/', "_").replace('+', "-");
    assert_eq!(
        problem(&format!("a:{url_safe}")),
        Some(KeysProblem::NotBase64)
    );
    assert_eq!(
        problem(&format!("a:{}", STANDARD.encode([1]).trim_end_matches('='))),
        Some(KeysProblem::NotBase64)
    );
}

#[test]
fn a_key_that_is_not_an_ed25519_pkcs8_document_is_refused() {
    let mut cut = ed25519_pkcs8_v1();
    cut.pop();

    assert_eq!(
        problem(&format!("a:{RSA_512}")),
        Some(KeysProblem::NotAnEd25519Key)
    );
    assert_eq!(
        problem(&entry("a", &cut)),
        Some(KeysProblem::NotAnEd25519Key)
    );
    assert_eq!(
        problem(&entry("a", &[0; 32])),
        Some(KeysProblem::NotAnEd25519Key)
    );
}

#[test]
fn a_problem_never_quotes_the_value() {
    let messages = [
        KeysProblem::Malformed,
        KeysProblem::DuplicateKid,
        KeysProblem::NotBase64,
        KeysProblem::NotAnEd25519Key,
        KeysProblem::Unusable,
        KeysProblem::WrongLength,
    ]
    .map(|problem| problem.to_string());

    assert!(messages.iter().all(|message| !message.contains(OPENSSL_V1)));
    assert_eq!(
        messages
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        6
    );
}

#[test]
fn an_hmac_key_is_32_bytes_in_standard_base64() {
    let key = [7; 32];

    let parsed = HmacKey::parse(&STANDARD.encode(key));

    assert_eq!(parsed.map(|key| key.fingerprint()).ok(), Some(sha256(&key)));
}

#[test]
fn an_hmac_key_of_another_length_or_not_in_base64_is_refused() {
    let problem = |text: &str| HmacKey::parse(text).err();

    assert_eq!(
        problem(&STANDARD.encode([7; 31])),
        Some(KeysProblem::WrongLength)
    );
    assert_eq!(
        problem(&STANDARD.encode([7; 33])),
        Some(KeysProblem::WrongLength)
    );
    assert_eq!(problem("not base64!"), Some(KeysProblem::NotBase64));
    assert_eq!(
        problem(STANDARD.encode([7; 32]).trim_end_matches('=')),
        Some(KeysProblem::NotBase64),
    );
}
