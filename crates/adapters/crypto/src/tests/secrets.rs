use std::collections::HashSet;
use std::fmt::Write as _;

use barras_identity::domain::ceremony::CeremonyId;
use barras_identity::domain::code::Code;
use barras_identity::domain::digests::AddressDigest;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::nonce::Nonce;
use barras_identity::domain::refresh_token::RefreshToken;
use barras_identity::ports::{Digester, SecretSource};

use crate::secrets::code_digits;
use crate::{HmacKey, RingSecrets};

// 32 bytes of 0x07. The expected digests below come from OpenSSL, as in
// `printf 'ana@example.com' | openssl dgst -sha256 -mac HMAC -macopt hexkey:0707…07`.
const KEY: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";

fn secrets() -> RingSecrets {
    RingSecrets::new(HmacKey::parse(KEY).expect("a key"))
}

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn address(text: &str) -> EmailAddress {
    EmailAddress::parse(text).expect("an address")
}

#[test]
fn a_draw_below_the_last_whole_million_is_a_code_of_six_digits() {
    assert_eq!(code_digits(0).as_deref(), Some("000000"));
    assert_eq!(code_digits(999_999).as_deref(), Some("999999"));
    assert_eq!(code_digits(1_000_000).as_deref(), Some("000000"));
    assert_eq!(code_digits(1_234_567).as_deref(), Some("234567"));
    assert_eq!(code_digits(4_293_999_999).as_deref(), Some("999999"));
}

#[test]
fn a_draw_past_the_last_whole_million_is_drawn_again() {
    // 2^32 is not a multiple of a million: the draws past 4,294,000,000 would make the codes
    // below 967,296 likelier than the rest.
    assert_eq!(code_digits(4_294_000_000), None);
    assert_eq!(code_digits(u32::MAX), None);
}

#[test]
fn a_code_has_six_digits_and_codes_differ() {
    let secrets = secrets();

    let codes = (0..64)
        .map(|_| {
            SecretSource::code(&secrets)
                .expect("a code")
                .as_str()
                .to_owned()
        })
        .collect::<Vec<_>>();

    assert!(
        codes
            .iter()
            .all(|code| code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit()))
    );
    assert!(
        codes.iter().collect::<HashSet<_>>().len() > 1,
        "the draws are random"
    );
}

#[test]
fn a_refresh_token_is_32_random_bytes_in_base64url_and_tokens_differ() {
    let secrets = secrets();

    let tokens = (0..64)
        .map(|_| {
            secrets
                .refresh_token()
                .expect("a token")
                .as_str()
                .to_owned()
        })
        .collect::<HashSet<_>>();

    assert_eq!(tokens.len(), 64);
    assert!(
        tokens
            .iter()
            .all(|token| token.len() == 43 && RefreshToken::parse(token).is_ok())
    );
}

#[test]
fn a_nonce_is_32_random_bytes_in_base64url_and_nonces_differ() {
    let secrets = secrets();

    let nonces = (0..64)
        .map(|_| {
            SecretSource::nonce(&secrets)
                .expect("a nonce")
                .as_str()
                .to_owned()
        })
        .collect::<HashSet<_>>();

    assert_eq!(nonces.len(), 64);
    assert!(
        nonces
            .iter()
            .all(|nonce| nonce.len() == 43 && Nonce::parse(nonce).is_ok())
    );
}

#[test]
fn a_ceremony_id_is_32_random_bytes_in_base64url_and_ids_differ() {
    let secrets = secrets();

    let ids = (0..64)
        .map(|_| {
            SecretSource::ceremony(&secrets)
                .expect("a ceremony id")
                .as_str()
                .to_owned()
        })
        .collect::<HashSet<_>>();

    assert_eq!(ids.len(), 64);
    assert!(
        ids.iter()
            .all(|id| id.len() == 43 && CeremonyId::parse(id).is_ok())
    );
}

#[test]
fn an_address_digest_is_the_hmac_of_the_canonical_address() {
    let digest = secrets().address(&address("Ana@Example.com"));

    assert_eq!(
        hex(digest.as_bytes()),
        "201908ccde6e450399f30f7c8f1dfa5da72101cc41d1c864edb92895e2c48cd8"
    );
}

#[test]
fn a_code_digest_is_the_hmac_of_the_address_digest_then_the_code() {
    let secrets = secrets();
    let address = secrets.address(&address("ana@example.com"));
    let code = Code::parse("012345").expect("a code");

    let digest = Digester::code(&secrets, &address, &code);
    let elsewhere = Digester::code(&secrets, &AddressDigest::from_bytes([0; 32]), &code);

    assert_eq!(
        hex(digest.as_bytes()),
        "2c6c322bb7627237282ba0678a151135427796a88acfc9ac66b413492c16cccd"
    );
    assert_ne!(digest, elsewhere, "a code is bound to its address");
}

#[test]
fn a_token_hash_is_the_sha256_of_the_tokens_text() {
    let token =
        RefreshToken::parse("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8").expect("a token");

    let hash = secrets().token(&token);

    // printf '%s' AAECAw…Hh8 | openssl dgst -sha256
    assert_eq!(
        hex(hash.as_bytes()),
        "ea866a757e4c38babfa8127cbe9a409d3e1f93a00ff1488ff735fcf917afffd0"
    );
}

#[test]
fn another_key_gives_other_digests() {
    let other = RingSecrets::new(HmacKey::parse(&format!("{}=", "A".repeat(43))).expect("a key"));
    let address = address("ana@example.com");

    assert_ne!(other.address(&address), secrets().address(&address));
}

#[test]
fn a_nonce_digest_is_the_sha256_of_the_nonces_text() {
    let nonce = Nonce::parse("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA").expect("a nonce");

    let digest = Digester::nonce(&secrets(), &nonce);

    // printf '%s' AQIDBA…HyA | shasum -a 256: the digest of the text the app sends back, not of
    // the 32 bytes it encodes (BAR-16 plan R1).
    assert_eq!(
        digest.to_hex(),
        "eb9f16800c9029ffca85695763d23c3ace71011cf40e9354acd810205e250f87"
    );
}
