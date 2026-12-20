use std::error::Error as _;

use barras_identity::domain::ceremony::PasskeyState;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::passkey::{
    CredentialId, NewPasskey, PasskeyOptions, PasskeyRecord, RegistrationAnswer,
};
use barras_identity::ports::{PasskeyCheck, PasskeyVerifier};
use barras_kernel::AppError as _;
use barras_kernel::UserId;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;

use crate::testing::SoftAuthenticator;
use crate::{Passkeys, RelyingParty, RelyingPartyError};

const RELYING_PARTY: &str = "barras.example";
const ORIGIN: &str = "https://barras.example";
// The SHA-256 fingerprints of two Android apps' signing certificates.
const APP: [u8; 32] = [7; 32];
const ANOTHER_APP: [u8; 32] = [9; 32];

// A passkey registered once with webauthn-rs 0.6.3, as the library wrote its record, and the test
// key that made it, in PKCS#8 and base64url: a version of the library that can no longer read it,
// or verify its key's signature against it, would lock every stored passkey out (ADR-0041).
const RECORD: &str = r#"{"cred":{"cred_id":"YmFycmFzLXBhc3NrZXktMQ","cred":{"type_":"ES256","key":{"EC_EC2":{"curve":"SECP256R1","x":"rurTCcEUhvuVaVIcMTuZ_FNwWFDrDgvsQgAiwk4IfgU","y":"TE2PYtBELVSOnJWwCyg8Vf_Hr8jYWWTsDPHHEp5fR3s"}}},"counter":0,"transports":null,"user_verified":true,"backup_eligible":true,"backup_state":true,"registration_policy":"required","extensions":{"cred_protect":"Ignored","hmac_create_secret":"NotRequested","appid":"NotRequested","cred_props":"Ignored"},"attestation":{"data":"None","metadata":"None"},"attestation_format":"none"}}"#;
const RECORD_KEY: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgSGs8fcSOYS862r-oV4gwAsIszf8wmMsYleyPk5wQvC-hRANCAASu6tMJwRSG-5VpUhwxO5n8U3BYUOsOC-xCACLCTgh-BUxNj2LQRC1UjpyVsAsoPFX_x6_I2Flk7AzxxxKeX0d7";
const RECORD_CREDENTIAL: &[u8; 16] = b"barras-passkey-1";
const RECORD_USER: &str = "01a27d00-ff3a-7748-a073-2cfed6293f81";

fn passkeys() -> Passkeys {
    let relying_party = RelyingParty::new(RELYING_PARTY, &[ORIGIN.to_owned()], &[APP, ANOTHER_APP])
        .expect("the relying party builds");
    Passkeys::new(relying_party)
}

fn android_origin(fingerprint: &[u8; 32]) -> String {
    format!(
        "android:apk-key-hash:{}",
        URL_SAFE_NO_PAD.encode(fingerprint)
    )
}

fn email() -> EmailAddress {
    EmailAddress::parse("ana@barras.example").expect("an address")
}

fn options_json(options: &PasskeyOptions) -> Value {
    serde_json::from_str(options.as_str()).expect("the options are JSON")
}

fn register(
    passkeys: &Passkeys,
    authenticator: &SoftAuthenticator,
    user: UserId,
    origin: &str,
) -> Result<NewPasskey, IdentityError> {
    let (options, state) = passkeys
        .start_registration(user, &email(), &[])
        .expect("a registration starts");
    let answer = authenticator.register(&options, origin);
    passkeys.finish_registration(&answer, &state)
}

fn sign_in(
    passkeys: &Passkeys,
    authenticator: &SoftAuthenticator,
    user: UserId,
    record: &PasskeyRecord,
    counter: u32,
) -> Result<PasskeyCheck, IdentityError> {
    sign_in_from(passkeys, authenticator, ORIGIN, user, record, counter)
}

fn sign_in_from(
    passkeys: &Passkeys,
    authenticator: &SoftAuthenticator,
    origin: &str,
    user: UserId,
    record: &PasskeyRecord,
    counter: u32,
) -> Result<PasskeyCheck, IdentityError> {
    let (options, state) = passkeys.start_sign_in().expect("a sign-in starts");
    let answer = authenticator.sign_in(&options, origin, user, counter);
    passkeys.finish_sign_in(&answer, &state, record)
}

fn registered(
    passkeys: &Passkeys,
    authenticator: &SoftAuthenticator,
    user: UserId,
) -> PasskeyRecord {
    register(passkeys, authenticator, user, ORIGIN)
        .expect("the passkey registers")
        .record
}

/// The record a sign-in with `counter` leaves, when the counter moves.
fn record_after(
    passkeys: &Passkeys,
    authenticator: &SoftAuthenticator,
    user: UserId,
    record: &PasskeyRecord,
    counter: u32,
) -> PasskeyRecord {
    match sign_in(passkeys, authenticator, user, record, counter) {
        Ok(PasskeyCheck::Verified(Some(changed))) => changed,
        other => panic!("expected a new record, got {other:?}"),
    }
}

fn code<T>(result: Result<T, IdentityError>) -> &'static str {
    match result {
        Ok(_) => "OK",
        Err(error) => error.code(),
    }
}

fn cause<T>(result: Result<T, IdentityError>) -> Option<String> {
    result
        .err()
        .and_then(|error| error.source().map(ToString::to_string))
}

#[test]
fn a_passkey_registers_and_signs_in_from_the_web_origin() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();

    let new = register(&passkeys, &authenticator, user, ORIGIN).expect("the passkey registers");

    assert_eq!(new.credential_id, authenticator.credential_id());
    assert!(sign_in(&passkeys, &authenticator, user, &new.record, 1).is_ok());
}

#[test]
fn a_passkey_registers_and_signs_in_from_each_android_app() {
    let passkeys = passkeys();
    let user = UserId::generate();

    for app in [APP, ANOTHER_APP] {
        let authenticator = SoftAuthenticator::new(RELYING_PARTY);
        let origin = android_origin(&app);
        let new =
            register(&passkeys, &authenticator, user, &origin).expect("the passkey registers");

        let signed_in = sign_in_from(&passkeys, &authenticator, &origin, user, &new.record, 1);

        assert!(signed_in.is_ok());
    }
}

#[test]
fn the_registration_options_require_a_discoverable_key_and_the_users_presence() {
    let passkeys = passkeys();
    let user = UserId::generate();
    let held = [
        CredentialId::new(vec![1; 16]).expect("an id"),
        CredentialId::new(vec![2; 32]).expect("an id"),
    ];

    let (options, _) = passkeys
        .start_registration(user, &email(), &held)
        .expect("a registration starts");
    let options = options_json(&options);

    let selection = &options["authenticatorSelection"];
    assert_eq!(selection["residentKey"], "required");
    assert_eq!(selection["requireResidentKey"], true);
    assert_eq!(selection["userVerification"], "required");
    assert_eq!(
        options["user"]["id"],
        URL_SAFE_NO_PAD.encode(user.as_uuid().as_bytes())
    );
    assert_eq!(options["user"]["name"], "ana@barras.example");
    assert_eq!(options["rp"]["id"], RELYING_PARTY);
    let excluded: Vec<String> = options["excludeCredentials"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|credential| credential["id"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        excluded,
        [
            URL_SAFE_NO_PAD.encode([1; 16]),
            URL_SAFE_NO_PAD.encode([2; 32])
        ]
    );
    assert!(options.get("mediation").is_none());
    assert!(options.get("publicKey").is_none());
}

#[test]
fn the_sign_in_options_require_the_users_presence_and_carry_no_mediation() {
    let (options, _) = passkeys().start_sign_in().expect("a sign-in starts");
    let options = options_json(&options);

    assert_eq!(options["userVerification"], "required");
    assert_eq!(options["rpId"], RELYING_PARTY);
    assert!(options["challenge"].is_string());
    assert!(options.get("mediation").is_none());
    assert!(options.get("publicKey").is_none());
}

#[test]
fn a_sign_in_whose_counter_moved_answers_the_new_record() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);

    let updated = record_after(&passkeys, &authenticator, user, &record, 5);

    assert_ne!(updated, record);
}

#[test]
fn a_counter_that_did_not_advance_is_refused_for_its_counter() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);
    let record = record_after(&passkeys, &authenticator, user, &record, 5);

    // Behind the counter stored or at it: one of two copies of the key has fallen behind.
    for counter in [0, 3, 5] {
        let check = sign_in(&passkeys, &authenticator, user, &record, counter);

        assert_eq!(check.expect("a check"), PasskeyCheck::CounterRefused);
    }
    let advanced = sign_in(&passkeys, &authenticator, user, &record, 6);
    assert!(matches!(advanced, Ok(PasskeyCheck::Verified(Some(_)))));
}

#[test]
fn a_bad_signature_with_a_counter_that_did_not_advance_is_refused_as_any_bad_answer() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);
    let record = record_after(&passkeys, &authenticator, user, &record, 5);
    let forger = authenticator.with_another_key();

    // The signature is judged first, so nobody without the key can raise the event.
    for counter in [0, 3, 5] {
        let forged = sign_in(&passkeys, &forger, user, &record, counter);

        assert_eq!(code(forged), "PASSKEY_INVALID");
    }
}

#[test]
fn a_sign_in_whose_counter_did_not_move_answers_no_record() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);

    let signed_in = sign_in(&passkeys, &authenticator, user, &record, 0);

    assert_eq!(
        signed_in.expect("the sign-in verifies"),
        PasskeyCheck::Verified(None)
    );
}

#[test]
fn the_committed_record_still_reads_and_verifies_its_keys_signature() {
    let key = URL_SAFE_NO_PAD
        .decode(RECORD_KEY)
        .expect("the key in base64url");
    let authenticator = SoftAuthenticator::from_key(RELYING_PARTY, &key, RECORD_CREDENTIAL);
    let user = UserId::parse(RECORD_USER).expect("a user id");
    let record = PasskeyRecord::new(RECORD.to_owned()).expect("a record");

    let signed_in = sign_in(&passkeys(), &authenticator, user, &record, 1);

    assert!(matches!(signed_in, Ok(PasskeyCheck::Verified(Some(_)))));
}

#[test]
fn a_registration_answered_for_another_ceremony_is_refused() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let (answered, _) = passkeys
        .start_registration(user, &email(), &[])
        .expect("a registration starts");
    let (_, state) = passkeys
        .start_registration(user, &email(), &[])
        .expect("a registration starts");

    let answer = authenticator.register(&answered, ORIGIN);

    assert_eq!(
        code(passkeys.finish_registration(&answer, &state)),
        "PASSKEY_INVALID"
    );
}

#[test]
fn a_sign_in_answered_for_another_ceremony_is_refused() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);
    let (answered, _) = passkeys.start_sign_in().expect("a sign-in starts");
    let (_, state) = passkeys.start_sign_in().expect("a sign-in starts");

    let answer = authenticator.sign_in(&answered, ORIGIN, user, 1);

    assert_eq!(
        code(passkeys.finish_sign_in(&answer, &state, &record)),
        "PASSKEY_INVALID"
    );
}

#[test]
fn a_sign_in_signed_by_another_key_is_refused() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);

    let forged = sign_in(
        &passkeys,
        &authenticator.with_another_key(),
        user,
        &record,
        1,
    );

    assert_eq!(code(forged), "PASSKEY_INVALID");
}

#[test]
fn an_answer_from_another_origin_is_refused() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);

    let registration = register(&passkeys, &authenticator, user, "https://other.example");
    let sign_in = sign_in_from(
        &passkeys,
        &authenticator,
        "https://other.example",
        user,
        &record,
        1,
    );

    assert_eq!(code(registration), "PASSKEY_INVALID");
    assert_eq!(code(sign_in), "PASSKEY_INVALID");
}

#[test]
fn an_android_app_the_relying_party_does_not_list_is_refused() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);
    let unlisted = android_origin(&[8; 32]);

    let registration = register(&passkeys, &authenticator, user, &unlisted);
    let sign_in = sign_in_from(&passkeys, &authenticator, &unlisted, user, &record, 1);

    assert_eq!(code(registration), "PASSKEY_INVALID");
    assert_eq!(code(sign_in), "PASSKEY_INVALID");
}

#[test]
fn an_answer_for_another_relying_party_is_refused() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let elsewhere = authenticator.for_relying_party("other.example");
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);

    let registration = register(&passkeys, &elsewhere, user, ORIGIN);
    let sign_in = sign_in(&passkeys, &elsewhere, user, &record, 1);

    assert_eq!(code(registration), "PASSKEY_INVALID");
    assert_eq!(code(sign_in), "PASSKEY_INVALID");
}

#[test]
fn a_registration_of_a_credential_its_options_excluded_is_refused() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let (options, state) = passkeys
        .start_registration(user, &email(), &[authenticator.credential_id()])
        .expect("a registration starts");

    let answer = authenticator.register(&options, ORIGIN);

    assert_eq!(
        code(passkeys.finish_registration(&answer, &state)),
        "PASSKEY_INVALID"
    );
}

#[test]
fn a_registration_whose_answer_names_another_credential_is_refused() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let (options, state) = passkeys
        .start_registration(UserId::generate(), &email(), &[])
        .expect("a registration starts");
    let answer = RegistrationAnswer {
        credential_id: CredentialId::new(vec![3; 16]).expect("an id"),
        ..authenticator.register(&options, ORIGIN)
    };

    assert_eq!(
        code(passkeys.finish_registration(&answer, &state)),
        "PASSKEY_INVALID"
    );
}

#[test]
fn a_state_the_library_cannot_read_is_unavailable() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let record = registered(&passkeys, &authenticator, user);
    let unreadable = PasskeyState::new("{}".to_owned()).expect("a state");
    let (registration, _) = passkeys
        .start_registration(user, &email(), &[])
        .expect("a registration starts");
    let (sign_in, _) = passkeys.start_sign_in().expect("a sign-in starts");

    let registered =
        passkeys.finish_registration(&authenticator.register(&registration, ORIGIN), &unreadable);
    let signed_in = passkeys.finish_sign_in(
        &authenticator.sign_in(&sign_in, ORIGIN, user, 1),
        &unreadable,
        &record,
    );

    let expected = Some("the passkey's ceremony could not be read".to_owned());
    assert_eq!(cause(registered), expected);
    assert_eq!(cause(signed_in), expected);
}

#[test]
fn a_record_the_library_cannot_read_is_unavailable() {
    let passkeys = passkeys();
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let user = UserId::generate();
    let unreadable = PasskeyRecord::new("{}".to_owned()).expect("a record");

    let signed_in = sign_in(&passkeys, &authenticator, user, &unreadable, 1);

    assert_eq!(
        cause(signed_in),
        Some("the passkey's record could not be read".to_owned())
    );
}

#[test]
fn an_unavailable_answer_names_its_code() {
    let passkeys = passkeys();
    let unreadable = PasskeyState::new("{}".to_owned()).expect("a state");
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let (options, _) = passkeys.start_sign_in().expect("a sign-in starts");
    let record = registered(&passkeys, &authenticator, UserId::generate());

    let answer = authenticator.sign_in(&options, ORIGIN, UserId::generate(), 1);

    assert_eq!(
        code(passkeys.finish_sign_in(&answer, &unreadable, &record)),
        "IDENTITY_UNAVAILABLE"
    );
}

#[test]
fn an_origin_outside_the_relying_party_is_refused() {
    for origins in [
        vec!["https://other.example".to_owned()],
        vec![ORIGIN.to_owned(), "https://other.example".to_owned()],
        vec!["not a url".to_owned()],
        vec![],
    ] {
        let built = RelyingParty::new(RELYING_PARTY, &origins, &[]);

        assert_eq!(built.err(), Some(RelyingPartyError::Origin));
    }
}

#[test]
fn a_relying_party_error_names_the_rule_and_never_the_value() {
    let refused = RelyingParty::new(RELYING_PARTY, &["https://other.example".to_owned()], &[])
        .expect_err("refused");

    assert!(!refused.to_string().contains("other.example"));
}

#[test]
fn a_relying_partys_debug_names_it_alone() {
    let relying_party = RelyingParty::new(
        RELYING_PARTY,
        &[ORIGIN.to_owned(), "https://app.barras.example".to_owned()],
        &[APP],
    )
    .expect("the relying party builds");

    assert_eq!(
        format!("{relying_party:?}"),
        r#"RelyingParty { id: "barras.example", .. }"#
    );
}
