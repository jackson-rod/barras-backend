use barras_capital::domain::draft::DraftSource;
use barras_capital::domain::fingerprint::Fingerprint;
use barras_capital::ports::Fingerprints as _;
use barras_kernel::UserId;

use super::hex;
use crate::{DraftFingerprints, HmacKey};

// 32 bytes of 0x2a. The expected digest below comes from OpenSSL, over the 16 bytes of the id and
// then `receipt` and each line, each after its length in 8 big-endian bytes.
const KEY: &str = "KioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKio=";
// 32 bytes of 0x00.
const OTHER_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn fingerprints(key: &str) -> DraftFingerprints {
    DraftFingerprints::new(HmacKey::parse(key).expect("a key"))
}

fn person() -> UserId {
    UserId::parse("0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c").expect("an id")
}

fn of(user: UserId, source: DraftSource, text: &[&str]) -> Fingerprint {
    let text: Vec<String> = text.iter().map(|line| (*line).to_owned()).collect();
    fingerprints(KEY).of(user, source, &text)
}

#[test]
fn the_fingerprint_of_a_receipt_is_this_one() {
    let receipt = of(
        person(),
        DraftSource::Receipt,
        &["Droguería", "TOTAL 12.500"],
    );

    // It must never change: a receipt read before would make a second draft.
    assert_eq!(
        hex(receipt.as_bytes()),
        "b2c44dece93e2e1a4236ca51b4333b3f896ea66dca52c20803d95143b36cdf11"
    );
}

#[test]
fn another_person_source_cut_order_or_key_gives_another_fingerprint() {
    let receipt = DraftSource::Receipt;
    let text = ["ab", "c"];
    let one = of(person(), receipt, &text);

    assert_eq!(one, of(person(), receipt, &text));
    assert_ne!(one, of(UserId::generate(), receipt, &text));
    assert_ne!(one, of(person(), DraftSource::Wallet, &text));
    assert_ne!(one, of(person(), receipt, &["a", "bc"]));
    assert_ne!(one, of(person(), receipt, &["abc"]));
    assert_ne!(one, of(person(), receipt, &["c", "ab"]));
    assert_ne!(one, of(person(), receipt, &["ab", "c", ""]));
    let owned = text.map(str::to_owned);
    assert_ne!(one, fingerprints(OTHER_KEY).of(person(), receipt, &owned));
}

#[test]
fn its_debug_shows_no_byte_of_the_key() {
    let shown = format!("{:?}", fingerprints(KEY));
    assert_eq!(shown, "DraftFingerprints(******)");
}
