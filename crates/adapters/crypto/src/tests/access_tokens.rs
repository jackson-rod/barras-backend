use barras_identity::domain::sign_in::{ACCESS_TOKEN_LIFETIME, IssuedToken};
use barras_identity::ports::AccessTokenIssuer;
use barras_kernel::{
    AccessTokenVerifier, AppError as _, AuthError, Entitlements, Plan, Principal, Role, SessionId,
    UserId,
};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

use crate::access_tokens::{AUDIENCE, ISSUER};
use crate::testing::{TestKeys, ed25519_pkcs8_v1};
use crate::{AccessTokenKeys, AccessTokens};

// A time with nanoseconds, which a token's seconds leave out.
fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(1_797_000_000_123_456_789).expect("a time")
}

// The start of the token's session, some minutes before `now`, with nanoseconds of its own.
fn signed_in_at() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(1_796_999_580_987_654_321).expect("a time")
}

fn whole_second(time: OffsetDateTime) -> OffsetDateTime {
    time.replace_nanosecond(0).expect("a time")
}

fn tokens(keys: &TestKeys) -> AccessTokens {
    AccessTokens::new(AccessTokenKeys::parse(&keys.access_token_keys).expect("keys"))
}

fn issue(tokens: &AccessTokens, user: UserId, entitlements: Entitlements) -> IssuedToken {
    tokens
        .issue(
            user,
            SessionId::generate(),
            Role::Trader,
            entitlements,
            signed_in_at(),
            now(),
        )
        .expect("a token")
}

fn header() -> Value {
    json!({ "alg": "EdDSA", "typ": "at+jwt", "kid": "test" })
}

fn claims() -> Value {
    let iat = now().unix_timestamp();
    json!({
        "sub": UserId::generate().to_string(),
        "sid": SessionId::generate().to_string(),
        "role": "trader",
        "plan": "LITE",
        "auth_time": signed_in_at().unix_timestamp(),
        "iat": iat,
        "exp": iat + 900,
        "iss": ISSUER,
        "aud": AUDIENCE,
    })
}

fn with(mut value: Value, name: &str, claim: Value) -> Value {
    value[name] = claim;
    value
}

fn without(mut value: Value, name: &str) -> Value {
    value.as_object_mut().expect("an object").remove(name);
    value
}

// The part of a token at `index`, as JSON.
fn part(token: &str, index: usize) -> Value {
    let text = token.split('.').nth(index).expect("a part");
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(text).expect("base64url")).expect("JSON")
}

fn verdict(keys: &TestKeys, token: &str) -> Result<Principal, AuthError> {
    tokens(keys).verify(token, now())
}

#[test]
fn a_token_verifies_as_the_principal_it_was_issued_for() {
    let keys = TestKeys::generate();
    let tokens = tokens(&keys);
    let user = UserId::generate();
    let session = SessionId::generate();
    let plan_end = now() + Duration::days(7);

    let issued = tokens
        .issue(
            user,
            session,
            Role::Trader,
            Entitlements::new(Plan::Pro, Some(plan_end)),
            signed_in_at(),
            now(),
        )
        .expect("a token");

    assert_eq!(
        issued.expires_at,
        whole_second(now()) + ACCESS_TOKEN_LIFETIME
    );
    let principal = tokens.verify(&issued.token, now());
    assert_eq!(
        principal,
        Ok(Principal {
            user_id: user,
            session_id: session,
            role: Role::Trader,
            entitlements: Entitlements::new(Plan::Pro, Some(whole_second(plan_end))),
            expires_at: issued.expires_at,
            signed_in_at: Some(whole_second(signed_in_at())),
        }),
    );
}

#[test]
fn a_token_without_the_sign_in_time_verifies_as_an_old_sign_in() {
    let keys = TestKeys::generate();

    // A token issued before the claim existed, signed by the same key.
    let token = keys.sign_claims(&header(), &without(claims(), "auth_time"));

    let principal = verdict(&keys, &token).map(|principal| principal.signed_in_at);
    assert_eq!(principal, Ok(None));
}

#[test]
fn a_token_carries_the_header_and_the_claims_of_the_spec() {
    let keys = TestKeys::generate();
    let user = UserId::generate();
    let session = SessionId::generate();
    let plan_end = now() + Duration::days(7);

    let pro = tokens(&keys)
        .issue(
            user,
            session,
            Role::Trader,
            Entitlements::new(Plan::Pro, Some(plan_end)),
            signed_in_at(),
            now(),
        )
        .expect("a token");
    let lite = issue(&tokens(&keys), user, Entitlements::lite());

    let iat = now().unix_timestamp();
    assert_eq!(
        part(&pro.token, 0),
        json!({ "alg": "EdDSA", "typ": "at+jwt", "kid": "test" })
    );
    assert_eq!(
        part(&pro.token, 1),
        json!({
            "sub": user.to_string(),
            "sid": session.to_string(),
            "role": "trader",
            "plan": "PRO",
            "plan_exp": plan_end.unix_timestamp(),
            "auth_time": signed_in_at().unix_timestamp(),
            "iat": iat,
            "exp": iat + 900,
            "iss": ISSUER,
            "aud": AUDIENCE,
        }),
    );
    assert!(
        part(&lite.token, 1).get("plan_exp").is_none(),
        "Lite has no end"
    );
    assert_eq!(part(&lite.token, 1)["plan"], "LITE");
}

#[test]
fn a_token_expires_at_its_exp() {
    let keys = TestKeys::generate();
    let tokens = tokens(&keys);
    let issued = issue(&tokens, UserId::generate(), Entitlements::lite());

    let before = tokens.verify(&issued.token, issued.expires_at - Duration::nanoseconds(1));
    let at = tokens.verify(&issued.token, issued.expires_at);

    assert!(before.is_ok());
    assert_eq!(at, Err(AuthError::Expired));
}

#[test]
fn a_token_signed_by_hand_as_the_issuer_signs_verifies() {
    let keys = TestKeys::generate();

    let token = keys.sign_claims(&header(), &claims());

    assert!(
        verdict(&keys, &token).is_ok(),
        "the forged tokens below differ in one thing"
    );
}

#[test]
fn a_token_for_another_audience_or_from_another_issuer_is_invalid() {
    let keys = TestKeys::generate();

    for claims in [
        with(claims(), "aud", json!("another-app")),
        with(claims(), "iss", json!("another-issuer")),
        with(claims(), "aud", json!([AUDIENCE, "another-app"])),
        // The app's tokens carry one audience, as a string: a list is refused, even of ours alone.
        with(claims(), "aud", json!([AUDIENCE])),
    ] {
        let token = keys.sign_claims(&header(), &claims);
        assert_eq!(verdict(&keys, &token), Err(AuthError::Invalid), "{claims}");
    }
}

#[test]
fn a_token_lacking_a_claim_or_holding_one_of_the_wrong_type_is_invalid() {
    let keys = TestKeys::generate();
    let mut cases = Vec::new();
    for name in ["sub", "sid", "role", "plan", "iat", "exp", "iss", "aud"] {
        cases.push(without(claims(), name));
        cases.push(with(claims(), name, json!(true)));
    }
    cases.push(with(claims(), "exp", json!("1797000900")));
    cases.push(with(claims(), "plan_exp", json!("1797000900")));
    cases.push(with(claims(), "auth_time", json!(true)));
    cases.push(with(claims(), "auth_time", json!("1796999580")));

    for claims in cases {
        let token = keys.sign_claims(&header(), &claims);
        assert_eq!(verdict(&keys, &token), Err(AuthError::Invalid), "{claims}");
    }
}

#[test]
fn a_token_whose_claims_name_nothing_known_is_invalid() {
    let keys = TestKeys::generate();

    for claims in [
        with(claims(), "sub", json!("not-a-user-id")),
        with(claims(), "sid", json!("not-a-session-id")),
        // A UUID, but not in the one spelling an id has.
        with(
            claims(),
            "sid",
            json!("0193A5B8-7C2E-7D4F-8A1B-3C5D7E9F0A1B"),
        ),
        with(claims(), "role", json!("admin")),
        with(claims(), "plan", json!("lite")),
        with(claims(), "plan", json!("GOLD")),
        with(claims(), "plan_exp", json!(i64::MAX)),
        with(claims(), "auth_time", json!(i64::MAX)),
        with(claims(), "exp", json!(i64::MAX)),
    ] {
        let token = keys.sign_claims(&header(), &claims);
        assert_eq!(verdict(&keys, &token), Err(AuthError::Invalid), "{claims}");
    }
}

#[test]
fn a_header_other_than_the_issuers_is_invalid() {
    let keys = TestKeys::generate();

    for header in [
        with(header(), "alg", json!("HS256")),
        with(header(), "alg", json!("none")),
        with(header(), "typ", json!("JWT")),
        without(header(), "typ"),
        with(header(), "kid", json!("another")),
        without(header(), "kid"),
    ] {
        let token = keys.sign_claims(&header, &claims());
        assert_eq!(verdict(&keys, &token), Err(AuthError::Invalid), "{header}");
    }
}

#[test]
fn an_unsigned_token_is_invalid() {
    let keys = TestKeys::generate();
    let token = keys.sign_claims(&with(header(), "alg", json!("none")), &claims());
    let unsigned = format!("{}.", token.rsplit_once('.').expect("three parts").0);

    assert_eq!(verdict(&keys, &unsigned), Err(AuthError::Invalid));
}

#[test]
fn a_token_with_a_changed_payload_is_invalid() {
    let keys = TestKeys::generate();
    let tokens = tokens(&keys);
    let mine = issue(&tokens, UserId::generate(), Entitlements::lite()).token;
    let theirs = issue(&tokens, UserId::generate(), Entitlements::lite()).token;
    let [header, _, signature] = mine.split('.').collect::<Vec<_>>()[..] else {
        panic!("three parts");
    };
    let payload = theirs.split('.').nth(1).expect("a payload");

    let changed = tokens.verify(&format!("{header}.{payload}.{signature}"), now());

    assert_eq!(changed, Err(AuthError::Invalid));
}

#[test]
fn a_token_signed_by_another_key_is_invalid_even_when_expired() {
    let keys = TestKeys::generate();
    let other = TestKeys::generate();
    let token = issue(&tokens(&other), UserId::generate(), Entitlements::lite()).token;

    let now = tokens(&keys).verify(&token, now());
    let later = tokens(&keys).verify(&token, self::now() + Duration::hours(1));

    assert_eq!(now, Err(AuthError::Invalid));
    assert_eq!(later, Err(AuthError::Invalid));
}

#[test]
fn text_that_is_no_token_is_invalid() {
    let keys = TestKeys::generate();

    for text in ["", "abc", "a.b.c", "....", "eyJhbGciOiJFZERTQSJ9.e30."] {
        assert_eq!(verdict(&keys, text), Err(AuthError::Invalid), "{text}");
    }
}

#[test]
fn in_a_rotation_the_first_key_signs_and_every_key_verifies() {
    let old_key = STANDARD.encode(ed25519_pkcs8_v1());
    let new_key = STANDARD.encode(ed25519_pkcs8_v1());
    let old = AccessTokens::new(AccessTokenKeys::parse(&format!("old:{old_key}")).expect("keys"));
    let both = AccessTokens::new(
        AccessTokenKeys::parse(&format!("new:{new_key},old:{old_key}")).expect("keys"),
    );
    let user = UserId::generate();

    let from_old = issue(&old, user, Entitlements::lite());
    let from_both = issue(&both, user, Entitlements::lite());

    assert_eq!(
        both.verify(&from_old.token, now())
            .map(|principal| principal.user_id),
        Ok(user)
    );
    assert_eq!(part(&from_both.token, 0)["kid"], "new");
    assert_eq!(old.verify(&from_both.token, now()), Err(AuthError::Invalid));
}

#[test]
fn a_token_whose_expiry_would_pass_the_last_time_is_not_issued() {
    let keys = TestKeys::generate();
    // 9999-12-31 23:59:59 UTC, the last second `time` holds.
    let last = OffsetDateTime::from_unix_timestamp(253_402_300_799).expect("a time");

    let issued = tokens(&keys).issue(
        UserId::generate(),
        SessionId::generate(),
        Role::Trader,
        Entitlements::lite(),
        last,
        last,
    );

    assert_eq!(
        issued.map_err(|error| error.code()),
        Err("IDENTITY_UNAVAILABLE")
    );
}
