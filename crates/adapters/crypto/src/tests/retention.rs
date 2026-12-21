use barras_identity::domain::email_address::EmailAddress;
use barras_identity::ports::{Digester as _, RetentionDigester as _};

use super::hex;
use crate::testing::TestKeys;
use crate::{HmacKey, RetentionDigests, RingSecrets};

// 32 bytes of 0x2a. The expected digest below comes from OpenSSL, as in
// `printf 'ana@example.com' | openssl dgst -sha256 -mac HMAC -macopt hexkey:2a2a…2a`.
const KEY: &str = "KioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKio=";
// 32 bytes of 0x00.
const OTHER_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn digests(key: &str) -> RetentionDigests {
    RetentionDigests::new(HmacKey::parse(key).expect("a key"))
}

fn address(text: &str) -> EmailAddress {
    EmailAddress::parse(text).expect("an address")
}

#[test]
fn a_retention_digest_is_the_hmac_of_the_canonical_address() {
    let digest = digests(KEY).address(&address("Ana@Example.com"));

    // The key never changes, so the digest of an address must never change either: a digest
    // kept before would no longer find its proof (BAR-112 plan S9).
    assert_eq!(
        hex(digest.as_bytes()),
        "0eb987479ef1f18f323a3062d9fd2c5d97a8f66b308fbe9576c13d4ad6a9e554"
    );
}

#[test]
fn the_same_address_under_the_same_key_gives_the_same_digest() {
    let address = address("ana@example.com");

    assert_eq!(
        digests(KEY).address(&address),
        digests(KEY).address(&address)
    );
}

#[test]
fn another_key_gives_another_digest() {
    let address = address("ana@example.com");

    assert_ne!(
        digests(KEY).address(&address),
        digests(OTHER_KEY).address(&address)
    );
}

#[test]
fn under_its_own_key_a_retention_digest_differs_from_the_sign_in_s_digest() {
    let keys = TestKeys::generate();
    let address = address("ana@example.com");

    let sign_in =
        RingSecrets::new(HmacKey::parse(&keys.hmac_key).expect("a key")).address(&address);
    let retained = digests(&keys.retention_key).address(&address);

    assert_ne!(retained.as_bytes(), sign_in.as_bytes());
}

#[test]
fn under_the_same_key_bytes_it_is_the_sign_in_s_digest_so_the_two_keys_must_differ() {
    let address = address("ana@example.com");

    // The same message as the address's digest, with no prefix of its own (BAR-112 plan S9): the
    // two keys alone keep the digests apart.
    let sign_in = RingSecrets::new(HmacKey::parse(KEY).expect("a key")).address(&address);

    assert_eq!(
        digests(KEY).address(&address).as_bytes(),
        sign_in.as_bytes()
    );
}

#[test]
fn its_debug_shows_no_byte_of_the_key() {
    assert_eq!(format!("{:?}", digests(KEY)), "RetentionDigests(******)");
}

#[test]
fn test_keys_draw_a_retention_key_of_their_own_in_the_shape_the_binary_reads() {
    let keys = TestKeys::generate();

    let retention = HmacKey::parse(&keys.retention_key).expect("32 bytes in standard base64");
    let hmac = HmacKey::parse(&keys.hmac_key).expect("32 bytes in standard base64");

    assert_ne!(retention.fingerprint(), hmac.fingerprint());
    assert_ne!(keys.retention_key, TestKeys::generate().retention_key);
}
