use std::sync::{Arc, Mutex};

use barras_identity::domain::digests::NonceDigest;
use barras_identity::domain::id_token::IdToken;
use barras_identity::domain::provider::Provider;
use barras_identity::domain::provider_identity::ProviderIdentity;
use barras_identity::ports::IdTokenVerifier;
use barras_kernel::AppError as _;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{Algorithm, EncodingKey};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

use crate::testing::{ID_TOKEN_KID, TestKeys};
use crate::{IdTokens, KeyMissing, NoUsableKey, PublishedKey};

const INVALID: Result<ProviderIdentity, &str> = Err("ID_TOKEN_INVALID");
const UNAVAILABLE: Result<ProviderIdentity, &str> = Err("SIGN_IN_UNAVAILABLE");

// Far from the system's clock, which would refuse every token at this time: a verifier that read
// it would fail every test that expects a pass. The nanoseconds are what a token's seconds leave
// out.
fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(1_000_000_000_123_456_789).expect("a time")
}

// Two audiences each, as an app on two platforms has.
fn audiences(provider: Provider) -> Vec<String> {
    match provider {
        Provider::Apple => vec!["co.barras.app".into(), "co.barras.web".into()],
        Provider::Google => vec![
            "123-ios.apps.googleusercontent.com".into(),
            "123-android.apps.googleusercontent.com".into(),
        ],
    }
}

fn issuer(provider: Provider) -> &'static str {
    match provider {
        Provider::Apple => "https://appleid.apple.com",
        Provider::Google => "https://accounts.google.com",
    }
}

fn nonce() -> NonceDigest {
    NonceDigest::from_bytes([0xab; 32])
}

fn claims(provider: Provider) -> Value {
    let iat = now().unix_timestamp();
    json!({
        "iss": issuer(provider),
        "aud": audiences(provider)[0],
        "sub": "001234.abcdef",
        "iat": iat,
        "exp": iat + 600,
        "nonce": nonce().to_hex(),
        "email": "ana@example.com",
        "email_verified": true,
    })
}

fn identity(provider: Provider) -> ProviderIdentity {
    ProviderIdentity {
        provider,
        subject: "001234.abcdef".into(),
        email: Some("ana@example.com".into()),
        email_verified: true,
        hosted_domain: None,
    }
}

fn with(mut value: Value, name: &str, claim: Value) -> Value {
    value[name] = claim;
    value
}

fn without(mut value: Value, name: &str) -> Value {
    value.as_object_mut().expect("an object").remove(name);
    value
}

/// Records each provider it is told of.
#[derive(Default)]
struct MissingKeys(Mutex<Vec<Provider>>);

impl MissingKeys {
    fn told(&self) -> Vec<Provider> {
        self.0.lock().expect("the lock").clone()
    }
}

impl KeyMissing for MissingKeys {
    fn key_missing(&self, provider: Provider) {
        self.0.lock().expect("the lock").push(provider);
    }
}

fn unloaded() -> (IdTokens, Arc<MissingKeys>) {
    let missing = Arc::new(MissingKeys::default());
    let id_tokens = IdTokens::new(
        &audiences(Provider::Apple),
        &audiences(Provider::Google),
        missing.clone(),
    );
    (id_tokens, missing)
}

// Both rings hold the test key: only the issuers and the audiences tell the providers apart.
fn loaded(keys: &TestKeys) -> (IdTokens, Arc<MissingKeys>) {
    let (id_tokens, missing) = unloaded();
    for provider in [Provider::Apple, Provider::Google] {
        assert_eq!(id_tokens.load(provider, [keys.id_token_key()]), Ok(1));
    }
    (id_tokens, missing)
}

fn verdict_at(
    id_tokens: &IdTokens,
    provider: Provider,
    token: &str,
    now: OffsetDateTime,
) -> Result<ProviderIdentity, &'static str> {
    let token = IdToken::parse(token).expect("the text of an ID token");
    id_tokens
        .verify(provider, &token, &nonce(), now)
        .map_err(|error| error.code())
}

fn verdict(
    id_tokens: &IdTokens,
    provider: Provider,
    token: &str,
) -> Result<ProviderIdentity, &'static str> {
    verdict_at(id_tokens, provider, token, now())
}

fn header() -> Value {
    json!({ "alg": "RS256", "kid": ID_TOKEN_KID, "typ": "JWT" })
}

// The parts of a token, joined back.
fn token_of(header: &Value, claims: &Value, signature: &str) -> String {
    let encode = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    format!("{}.{}.{signature}", encode(header), encode(claims))
}

#[test]
fn a_token_signed_with_the_test_key_verifies_as_its_identity() {
    let keys = TestKeys::generate();
    let (id_tokens, missing) = loaded(&keys);

    for provider in [Provider::Apple, Provider::Google] {
        let token = keys.sign_id_token(&claims(provider));
        assert_eq!(
            verdict(&id_tokens, provider, &token),
            Ok(identity(provider))
        );
    }
    assert!(missing.told().is_empty());
}

#[test]
fn each_audience_given_at_new_is_accepted() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);

    for provider in [Provider::Apple, Provider::Google] {
        for audience in audiences(provider) {
            let token = keys.sign_id_token(&with(claims(provider), "aud", json!(audience)));
            assert_eq!(
                verdict(&id_tokens, provider, &token),
                Ok(identity(provider)),
                "{audience}"
            );
        }
    }
}

#[test]
fn google_accepts_its_issuer_without_the_scheme() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);

    let token = keys.sign_id_token(&with(
        claims(Provider::Google),
        "iss",
        json!("accounts.google.com"),
    ));

    assert_eq!(
        verdict(&id_tokens, Provider::Google, &token),
        Ok(identity(Provider::Google))
    );
}

#[test]
fn a_token_passes_up_to_60_seconds_past_its_exp_at_the_time_given() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);
    // One long before the system's clock and one long after it, so that neither verdict can come
    // from that clock.
    for exp in [1_000_000_000_i64, 4_000_000_000] {
        let token = keys.sign_id_token(&with(claims(Provider::Apple), "exp", json!(exp)));
        let expires_at = OffsetDateTime::from_unix_timestamp(exp).expect("a time");
        let at =
            |past: Duration| verdict_at(&id_tokens, Provider::Apple, &token, expires_at + past);

        assert_eq!(at(Duration::ZERO), Ok(identity(Provider::Apple)), "{exp}");
        assert_eq!(
            at(Duration::seconds(60)),
            Ok(identity(Provider::Apple)),
            "{exp}"
        );
        assert_eq!(at(Duration::seconds(61)), INVALID, "{exp}");
        assert_eq!(
            at(Duration::seconds(60) + Duration::nanoseconds(1)),
            INVALID,
            "{exp}"
        );
    }
}

#[test]
fn an_expiry_at_the_end_of_the_calendar_verifies_and_one_past_any_calendar_is_invalid() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);
    // 9999-12-31T23:59:59Z, the last second `time` represents.
    let last = keys.sign_id_token(&with(
        claims(Provider::Apple),
        "exp",
        json!(253_402_300_799_i64),
    ));
    assert_eq!(
        verdict(&id_tokens, Provider::Apple, &last),
        Ok(identity(Provider::Apple))
    );

    for exp in [i64::MAX, i64::MIN] {
        let token = keys.sign_id_token(&with(claims(Provider::Apple), "exp", json!(exp)));
        assert_eq!(
            verdict(&id_tokens, Provider::Apple, &token),
            INVALID,
            "{exp}"
        );
    }
}

#[test]
fn a_claim_wrong_in_turn_is_invalid() {
    let keys = TestKeys::generate();
    let (id_tokens, missing) = loaded(&keys);
    let apple = claims(Provider::Apple);
    let another_nonce = NonceDigest::from_bytes([0xcd; 32]).to_hex();
    let cases = [
        with(apple.clone(), "iss", json!("https://appleid.apple.com/")),
        with(apple.clone(), "iss", json!("https://accounts.google.com")),
        with(apple.clone(), "iss", json!(["https://appleid.apple.com"])),
        with(apple.clone(), "aud", json!("co.barras.other")),
        with(
            apple.clone(),
            "aud",
            json!(["co.barras.app", "co.barras.other"]),
        ),
        with(apple.clone(), "aud", json!(["co.barras.app"])),
        with(apple.clone(), "nonce", json!(another_nonce)),
        with(
            apple.clone(),
            "nonce",
            json!(nonce().to_hex().to_uppercase()),
        ),
        with(
            apple.clone(),
            "nonce",
            json!(URL_SAFE_NO_PAD.encode([0xab; 32])),
        ),
        with(apple.clone(), "sub", json!(1234)),
        with(apple.clone(), "sub", json!("")),
        with(apple.clone(), "exp", json!("1000000600")),
        with(apple.clone(), "exp", json!(1_000_000_600.5)),
        with(apple.clone(), "email", json!(true)),
        with(apple.clone(), "email_verified", json!(1)),
        with(apple.clone(), "hd", json!(["barras.co"])),
        without(apple.clone(), "iss"),
        without(apple.clone(), "aud"),
        without(apple.clone(), "sub"),
        without(apple.clone(), "exp"),
        without(apple.clone(), "nonce"),
        json!([apple.clone()]),
        json!("claims"),
    ];

    for claims in cases {
        let token = keys.sign_id_token(&claims);
        assert_eq!(
            verdict(&id_tokens, Provider::Apple, &token),
            INVALID,
            "{claims}"
        );
    }
    assert!(missing.told().is_empty());
}

#[test]
fn a_token_of_one_provider_is_invalid_as_the_other() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);

    for (signed_for, verified_as) in [
        (Provider::Apple, Provider::Google),
        (Provider::Google, Provider::Apple),
    ] {
        let token = keys.sign_id_token(&claims(signed_for));
        assert_eq!(verdict(&id_tokens, verified_as, &token), INVALID);
    }
}

#[test]
fn a_header_other_than_rs256_with_a_kid_is_invalid_and_tells_no_one() {
    let keys = TestKeys::generate();
    let (id_tokens, missing) = loaded(&keys);
    // Each signed with RS256 by the test key: only the header differs from a token that passes.
    let headers = [
        with(header(), "alg", json!("HS256")),
        with(header(), "alg", json!("ES256")),
        with(header(), "alg", json!("RS384")),
        with(header(), "alg", json!("PS256")),
        with(header(), "alg", json!("EdDSA")),
        with(header(), "alg", json!("none")),
        with(header(), "alg", json!("rs256")),
        without(header(), "alg"),
        with(header(), "kid", json!(7)),
        without(header(), "kid"),
        json!("RS256"),
        // A kid no ring holds: no token of another algorithm sends the refresher to fetch.
        json!({ "alg": "HS256", "kid": "rotated" }),
        json!({ "alg": "ES256", "kid": "rotated" }),
    ];

    for header in headers {
        let token = keys.sign_id_token_with_header(&header, &claims(Provider::Apple));
        assert_eq!(
            verdict(&id_tokens, Provider::Apple, &token),
            INVALID,
            "{header}"
        );
    }
    assert!(missing.told().is_empty());
}

#[test]
fn an_hs256_token_keyed_with_the_published_key_is_invalid() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);
    let published = keys.id_token_key();
    let n = published.n.expect("a modulus");
    let secrets = [
        n.clone().into_bytes(),
        URL_SAFE_NO_PAD.decode(&n).expect("base64url"),
    ];

    for secret in secrets {
        let header = with(header(), "alg", json!("HS256"));
        let claims = claims(Provider::Apple);
        let message = token_of(&header, &claims, "");
        let message = message.trim_end_matches('.');
        let key = EncodingKey::from_secret(&secret).expect("a secret");
        let signature = jsonwebtoken::crypto::sign(message.as_bytes(), &key, Algorithm::HS256)
            .expect("a signature");
        let token = format!("{message}.{signature}");

        assert_eq!(verdict(&id_tokens, Provider::Apple, &token), INVALID);
    }
}

#[test]
fn an_unsigned_token_is_invalid() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);
    let claims = claims(Provider::Apple);

    for header in [header(), with(header(), "alg", json!("none"))] {
        let token = token_of(&header, &claims, "");
        assert_eq!(
            verdict(&id_tokens, Provider::Apple, &token),
            INVALID,
            "{header}"
        );
    }
}

#[test]
fn a_token_with_a_changed_payload_is_invalid() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);
    let token = keys.sign_id_token(&claims(Provider::Apple));
    let signature = token.rsplit('.').next().expect("a signature");

    let changed = token_of(
        &header(),
        &with(claims(Provider::Apple), "sub", json!("someone.else")),
        signature,
    );

    assert_eq!(verdict(&id_tokens, Provider::Apple, &changed), INVALID);
}

#[test]
fn a_token_signed_by_another_key_under_the_same_kid_is_invalid() {
    let keys = TestKeys::generate();
    let (id_tokens, missing) = loaded(&keys);

    let token = keys.sign_id_token_with_another_key(&claims(Provider::Apple));

    assert_eq!(verdict(&id_tokens, Provider::Apple, &token), INVALID);
    assert!(missing.told().is_empty(), "the kid is known");
}

#[test]
fn text_that_is_no_token_is_invalid() {
    let keys = TestKeys::generate();
    let (id_tokens, missing) = loaded(&keys);

    for text in ["a", "a.b", "a.b.c", "a.b.c.d", "..", "é.é.é"] {
        assert_eq!(
            verdict(&id_tokens, Provider::Apple, text),
            INVALID,
            "{text}"
        );
    }
    assert!(missing.told().is_empty());
}

#[test]
fn an_unknown_kid_is_invalid_and_tells_key_missing_its_provider_once() {
    let keys = TestKeys::generate();

    for provider in [Provider::Apple, Provider::Google] {
        let (id_tokens, missing) = loaded(&keys);
        let token = keys
            .sign_id_token_with_header(&with(header(), "kid", json!("rotated")), &claims(provider));

        assert_eq!(verdict(&id_tokens, provider, &token), INVALID);
        assert_eq!(missing.told(), [provider]);
    }
}

#[test]
fn a_ring_never_loaded_is_unavailable_whatever_the_token() {
    let keys = TestKeys::generate();
    let (id_tokens, missing) = unloaded();
    assert_eq!(
        id_tokens.load(Provider::Apple, [keys.id_token_key()]),
        Ok(1)
    );

    let google = keys.sign_id_token(&claims(Provider::Google));
    assert_eq!(verdict(&id_tokens, Provider::Google, &google), UNAVAILABLE);
    assert_eq!(verdict(&id_tokens, Provider::Google, "a"), UNAVAILABLE);
    let apple = keys.sign_id_token(&claims(Provider::Apple));
    assert_eq!(
        verdict(&id_tokens, Provider::Apple, &apple),
        Ok(identity(Provider::Apple))
    );
    assert!(missing.told().is_empty());
}

#[test]
fn a_set_keeps_its_usable_keys_and_skips_the_others() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = unloaded();
    let usable = keys.id_token_key();
    let unlabelled = PublishedKey {
        kid: Some("unlabelled".into()),
        alg: None,
        usage: None,
        ..usable.clone()
    };
    let mut set = foreign_keys(&usable);
    set.push(usable);
    set.push(unlabelled);

    assert_eq!(id_tokens.load(Provider::Apple, set), Ok(2));

    let token = keys.sign_id_token(&claims(Provider::Apple));
    assert_eq!(
        verdict(&id_tokens, Provider::Apple, &token),
        Ok(identity(Provider::Apple))
    );
    let unlabelled = keys.sign_id_token_with_header(
        &with(header(), "kid", json!("unlabelled")),
        &claims(Provider::Apple),
    );
    assert_eq!(
        verdict(&id_tokens, Provider::Apple, &unlabelled),
        Ok(identity(Provider::Apple))
    );
}

#[test]
fn a_set_of_foreign_keys_alone_is_no_usable_key_and_leaves_the_ring_it_had() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);
    let usable = keys.id_token_key();

    for key in foreign_keys(&usable) {
        let kid = key.kid.clone();
        assert_eq!(
            id_tokens.load(Provider::Apple, [key]),
            Err(NoUsableKey),
            "{kid:?}"
        );
    }
    assert_eq!(id_tokens.load(Provider::Apple, []), Err(NoUsableKey));
    assert_eq!(
        id_tokens.load(Provider::Apple, foreign_keys(&usable)),
        Err(NoUsableKey)
    );

    let token = keys.sign_id_token(&claims(Provider::Apple));
    assert_eq!(
        verdict(&id_tokens, Provider::Apple, &token),
        Ok(identity(Provider::Apple))
    );
}

#[test]
fn a_set_never_loaded_stays_unavailable_after_a_set_of_foreign_keys() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = unloaded();

    assert_eq!(
        id_tokens.load(Provider::Apple, foreign_keys(&keys.id_token_key())),
        Err(NoUsableKey)
    );

    let token = keys.sign_id_token(&claims(Provider::Apple));
    assert_eq!(verdict(&id_tokens, Provider::Apple, &token), UNAVAILABLE);
}

#[test]
fn a_new_set_replaces_the_old_one_whole() {
    let keys = TestKeys::generate();
    let (id_tokens, missing) = loaded(&keys);
    let rotated = PublishedKey {
        kid: Some("rotated".into()),
        ..keys.id_token_key()
    };

    assert_eq!(id_tokens.load(Provider::Apple, [rotated]), Ok(1));

    let old = keys.sign_id_token(&claims(Provider::Apple));
    assert_eq!(verdict(&id_tokens, Provider::Apple, &old), INVALID);
    assert_eq!(missing.told(), [Provider::Apple]);
    let new = keys.sign_id_token_with_header(
        &with(header(), "kid", json!("rotated")),
        &claims(Provider::Apple),
    );
    assert_eq!(
        verdict(&id_tokens, Provider::Apple, &new),
        Ok(identity(Provider::Apple))
    );
    let google = keys.sign_id_token(&claims(Provider::Google));
    assert_eq!(
        verdict(&id_tokens, Provider::Google, &google),
        Ok(identity(Provider::Google)),
        "each provider has a ring of its own"
    );
}

#[test]
fn a_kid_given_twice_counts_once() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = unloaded();

    assert_eq!(
        id_tokens.load(Provider::Apple, [keys.id_token_key(), keys.id_token_key()]),
        Ok(1)
    );
}

#[test]
fn email_verified_is_true_only_as_true_or_the_text_true() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);
    let cases = [
        (json!(true), true),
        (json!("true"), true),
        (json!(false), false),
        (json!("false"), false),
        (json!("TRUE"), false),
        (json!("yes"), false),
    ];

    for (value, verified) in cases {
        let token = keys.sign_id_token(&with(
            claims(Provider::Apple),
            "email_verified",
            value.clone(),
        ));
        let read =
            verdict(&id_tokens, Provider::Apple, &token).map(|identity| identity.email_verified);
        assert_eq!(read, Ok(verified), "{value}");
    }

    let unsaid = keys.sign_id_token(&without(claims(Provider::Apple), "email_verified"));
    let read =
        verdict(&id_tokens, Provider::Apple, &unsaid).map(|identity| identity.email_verified);
    assert_eq!(read, Ok(false));
}

#[test]
fn hd_and_email_come_through_as_given_and_are_absent_when_the_token_has_none() {
    let keys = TestKeys::generate();
    let (id_tokens, _) = loaded(&keys);

    let hosted = keys.sign_id_token(&with(claims(Provider::Google), "hd", json!("Barras.co")));
    assert_eq!(
        verdict(&id_tokens, Provider::Google, &hosted),
        Ok(ProviderIdentity {
            hosted_domain: Some("Barras.co".into()),
            ..identity(Provider::Google)
        })
    );

    let bare = keys.sign_id_token(&without(
        without(claims(Provider::Google), "email"),
        "email_verified",
    ));
    assert_eq!(
        verdict(&id_tokens, Provider::Google, &bare),
        Ok(ProviderIdentity {
            email: None,
            email_verified: false,
            ..identity(Provider::Google)
        })
    );
}

#[test]
fn a_published_key_shows_neither_its_modulus_nor_its_exponent() {
    let keys = TestKeys::generate();
    let key = keys.id_token_key();
    let shown = format!("{key:?}");

    for part in [key.n, key.e] {
        let part = part.expect("a part of the key");
        assert!(!shown.contains(&part), "{shown}");
    }
    assert!(shown.contains(ID_TOKEN_KID), "{shown}");
}

// Keys of the test key's material that R8 leaves out, each for one reason.
fn foreign_keys(usable: &PublishedKey) -> Vec<PublishedKey> {
    let other = |change: fn(&mut PublishedKey)| {
        let mut key = usable.clone();
        change(&mut key);
        key
    };
    vec![
        other(|key| key.kty = Some("EC".into())),
        other(|key| key.kty = Some("rsa".into())),
        other(|key| key.kty = None),
        other(|key| key.alg = Some("RS384".into())),
        other(|key| key.alg = Some("RSA-OAEP".into())),
        other(|key| key.usage = Some("enc".into())),
        other(|key| key.kid = None),
        other(|key| key.n = None),
        other(|key| key.e = None),
        other(|key| key.n = Some("not base64url!".into())),
        other(|key| key.e = Some("AQ AB".into())),
    ]
}
