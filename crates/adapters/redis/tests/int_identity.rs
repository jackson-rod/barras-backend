//! The identity module's stores against a real Valkey, in a container of each test's own: the
//! email codes' challenges, weighed, counted and spent one guess at a time however many arrive
//! at once; the limits on asking for a code and on guessing one, on Valkey's clock; the nonces,
//! each spent once however many sign-ins race for it; and the passkeys' ceremonies, each taken
//! once however many finishes race for it (BAR-14 spec §3.2, §3.9, §3.10; BAR-15 plan, task 10;
//! BAR-16 plan, task 3; BAR-95 plan, task 6).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // an integration test: a step that fails must fail the test

use std::net::IpAddr;
use std::time::{Duration as StdDuration, Instant};

use barras_adapter_redis::{
    Valkey, ValkeyCeremonies, ValkeyCodeChallenges, ValkeyNonces, ValkeySignInLimits, ValkeyUrl,
};
use barras_identity::domain::ceremony::{
    CEREMONY_LIFETIME, Ceremony, CeremonyId, CeremonyKind, PasskeyState,
};
use barras_identity::domain::code::{Code, Guesses};
use barras_identity::domain::consent::ConsentVersion;
use barras_identity::domain::digests::{AddressDigest, CodeDigest, NonceDigest};
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::nonce::Nonce;
use barras_identity::ports::{Attempt, CeremonyStore, CodeChallenges, NonceStore, SignInLimits};
use barras_kernel::{AppError, UserId};
use barras_testkit::{ValkeyContainer, closed_port};
use time::Duration;
use tokio::task::JoinSet;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const HOUR: StdDuration = StdDuration::from_secs(60 * 60);

/// Every command gives up after a second; a test allows the margin a busy machine needs on top, a
/// second, which still fails a call that waited twice the limit.
const SECOND_AND_MARGIN: StdDuration = StdDuration::from_secs(2);

fn client(container: &ValkeyContainer) -> Valkey {
    Valkey::new(&ValkeyUrl::parse(container.url()).unwrap()).unwrap()
}

fn address(byte: u8) -> AddressDigest {
    AddressDigest::from_bytes([byte; 32])
}

fn code(byte: u8) -> CodeDigest {
    CodeDigest::from_bytes([byte; 32])
}

fn hex(byte: u8) -> String {
    format!("{byte:02x}").repeat(32)
}

fn nonce(byte: u8) -> NonceDigest {
    NonceDigest::from_bytes([byte; 32])
}

fn nonce_key(byte: u8) -> String {
    format!("barras:auth:nonce:{}", hex(byte))
}

/// `count` consumes of `nonce`, sent at once.
async fn consumes_at_once(nonces: &ValkeyNonces, nonce: NonceDigest, count: usize) -> Vec<bool> {
    let mut consumes = JoinSet::new();
    for _ in 0..count {
        let nonces = nonces.clone();
        consumes.spawn(async move { nonces.consume(&nonce).await.unwrap() });
    }
    consumes.join_all().await
}

fn consent() -> ConsentVersion {
    ConsentVersion::parse("draft-1").unwrap()
}

fn peer(text: &str) -> IpAddr {
    text.parse().unwrap()
}

/// Valkey's clock, in milliseconds since the Unix epoch.
fn valkey_now_ms(container: &ValkeyContainer) -> u64 {
    let time = container.cli(&["TIME"]);
    let mut parts = time.lines().map(|part| part.trim().parse::<u64>().unwrap());
    let (seconds, micros) = (parts.next().unwrap(), parts.next().unwrap());
    seconds * 1000 + micros / 1000
}

/// The key that counts `address`'s wrong guesses in the window numbered `window`.
fn wrong_key_of(address: u8, window: u64) -> String {
    format!("barras:auth:wrong:{}:{window}", hex(address))
}

/// The key that counts `address`'s wrong guesses in the window of `window_ms` Valkey is in.
fn wrong_key(container: &ValkeyContainer, address: u8, window_ms: u64) -> String {
    wrong_key_of(address, valkey_now_ms(container) / window_ms)
}

/// Waits until a window of `window_ms` of Valkey's clock has just begun, and answers its number.
async fn start_of_a_window(container: &ValkeyContainer, window_ms: u64) -> u64 {
    let now = valkey_now_ms(container);
    let left = window_ms - now % window_ms;
    tokio::time::sleep(StdDuration::from_millis(left + 20)).await;
    now / window_ms + 1
}

/// `count` guesses of `guess` at `address`'s challenge, sent at once.
async fn guesses_at_once(
    store: &ValkeyCodeChallenges,
    address: AddressDigest,
    guess: CodeDigest,
    count: usize,
) -> Vec<Attempt> {
    let mut guesses = JoinSet::new();
    for _ in 0..count {
        let store = store.clone();
        guesses.spawn(async move { store.attempt(address, guess, Code::GUESSES).await.unwrap() });
    }
    guesses.join_all().await
}

async fn store(challenges: &ValkeyCodeChallenges, address: AddressDigest, code: CodeDigest) {
    challenges
        .store(address, code, consent(), Code::LIFETIME)
        .await
        .unwrap();
}

fn count_of(attempts: &[Attempt], kind: fn(&Attempt) -> bool) -> usize {
    attempts.iter().filter(|attempt| kind(attempt)).count()
}

fn retry_after(error: IdentityError) -> StdDuration {
    match error {
        IdentityError::RateLimited { retry_after } => retry_after,
        other => panic!("expected RATE_LIMITED, got {}", other.code()),
    }
}

#[tokio::test]
async fn a_challenge_keeps_the_code_s_digest_alone_and_expires_with_the_code() {
    let container = ValkeyContainer::start().await;
    let challenges = client(&container).code_challenges();

    store(&challenges, address(0xa1), code(0xc1)).await;

    let key = format!("barras:auth:code:{}", hex(0xa1));
    assert_eq!(
        container.cli(&["HGETALL", &key]),
        format!("code\n{}\nattempts\n0\nconsent\ndraft-1", hex(0xc1))
    );
    let ttl: u64 = container.cli(&["PTTL", &key]).parse().unwrap();
    assert!(ttl > 590_000 && ttl <= 600_000, "{ttl}");
    assert_eq!(container.cli(&["KEYS", "*"]), key);
}

#[tokio::test]
async fn ten_wrong_guesses_at_once_spend_the_five_attempts_and_end_the_challenge() {
    let container = ValkeyContainer::start().await;
    let challenges = client(&container).code_challenges();
    store(&challenges, address(0xa1), code(0xc1)).await;

    let attempts = guesses_at_once(&challenges, address(0xa1), code(0xee), 10).await;

    let mut left: Vec<u32> = attempts
        .iter()
        .filter_map(|attempt| match attempt {
            Attempt::Wrong { attempts_left } => Some(*attempts_left),
            _ => None,
        })
        .collect();
    left.sort_unstable();
    assert_eq!(left, [0, 1, 2, 3, 4], "{attempts:?}");
    assert_eq!(
        count_of(&attempts, |attempt| *attempt == Attempt::NoChallenge),
        5
    );
    assert_eq!(
        challenges
            .attempt(address(0xa1), code(0xc1), Code::GUESSES)
            .await
            .unwrap(),
        Attempt::NoChallenge,
        "the right code comes too late"
    );
}

#[tokio::test]
async fn two_right_codes_at_once_sign_in_once() {
    let container = ValkeyContainer::start().await;
    let challenges = client(&container).code_challenges();
    store(&challenges, address(0xa1), code(0xc1)).await;

    let attempts = guesses_at_once(&challenges, address(0xa1), code(0xc1), 2).await;

    assert_eq!(
        count_of(&attempts, |attempt| *attempt == Attempt::Signed(consent())),
        1,
        "{attempts:?}"
    );
    assert_eq!(
        count_of(&attempts, |attempt| *attempt == Attempt::NoChallenge),
        1
    );
}

#[tokio::test]
async fn a_challenge_is_gone_once_its_lifetime_has_passed() {
    let container = ValkeyContainer::start().await;
    let challenges = client(&container).code_challenges();
    challenges
        .store(address(0xa1), code(0xc1), consent(), Duration::seconds(1))
        .await
        .unwrap();

    tokio::time::sleep(StdDuration::from_millis(1100)).await;

    assert_eq!(
        challenges
            .attempt(address(0xa1), code(0xc1), Code::GUESSES)
            .await
            .unwrap(),
        Attempt::NoChallenge
    );
}

#[tokio::test]
async fn a_new_code_replaces_the_old_one_and_its_attempts() {
    let container = ValkeyContainer::start().await;
    let challenges = client(&container).code_challenges();
    store(&challenges, address(0xa1), code(0xc1)).await;
    guesses_at_once(&challenges, address(0xa1), code(0xee), 2).await;

    store(&challenges, address(0xa1), code(0xc2)).await;

    assert_eq!(
        challenges
            .attempt(address(0xa1), code(0xc1), Code::GUESSES)
            .await
            .unwrap(),
        Attempt::Wrong { attempts_left: 4 },
        "the old code is wrong now, and the new one has all its attempts"
    );
    assert_eq!(
        challenges
            .attempt(address(0xa1), code(0xc2), Code::GUESSES)
            .await
            .unwrap(),
        Attempt::Signed(consent())
    );
}

#[tokio::test]
async fn an_address_past_its_wrong_guesses_of_the_window_is_locked_without_spending_its_code() {
    let container = ValkeyContainer::start().await;
    let challenges = client(&container).code_challenges();
    // Eight wrong guesses in the window, across two codes.
    store(&challenges, address(0xa1), code(0xc1)).await;
    guesses_at_once(&challenges, address(0xa1), code(0xee), 5).await;
    store(&challenges, address(0xa1), code(0xc2)).await;
    guesses_at_once(&challenges, address(0xa1), code(0xee), 3).await;
    store(&challenges, address(0xa1), code(0xc3)).await;

    let attempts = guesses_at_once(&challenges, address(0xa1), code(0xee), 5).await;

    assert_eq!(
        count_of(&attempts, |attempt| matches!(
            attempt,
            Attempt::Wrong { .. }
        )),
        2,
        "{attempts:?}"
    );
    let locked: Vec<StdDuration> = attempts
        .iter()
        .filter_map(|attempt| match attempt {
            Attempt::Locked { retry_after } => Some(*retry_after),
            _ => None,
        })
        .collect();
    assert_eq!(locked.len(), 3, "{attempts:?}");
    assert!(
        locked
            .iter()
            .all(|wait| !wait.is_zero() && wait.as_millis() <= u128::from(DAY_MS))
    );
    let right = challenges
        .attempt(address(0xa1), code(0xc3), Code::GUESSES)
        .await
        .unwrap();
    assert!(
        matches!(right, Attempt::Locked { .. }),
        "a locked address's right code is not compared either: {right:?}"
    );
    let key = format!("barras:auth:code:{}", hex(0xa1));
    assert_eq!(container.cli(&["HGET", &key, "attempts"]), "2");
    assert_eq!(
        container.cli(&["GET", &wrong_key(&container, 0xa1, DAY_MS)]),
        "10"
    );
}

#[tokio::test]
async fn a_guess_without_a_live_challenge_counts_nothing() {
    let container = ValkeyContainer::start().await;
    let challenges = client(&container).code_challenges();

    let attempts = guesses_at_once(&challenges, address(0xa1), code(0xee), 20).await;
    store(&challenges, address(0xa1), code(0xc1)).await;
    let after = challenges
        .attempt(address(0xa1), code(0xee), Code::GUESSES)
        .await
        .unwrap();

    assert_eq!(
        count_of(&attempts, |attempt| *attempt == Attempt::NoChallenge),
        20
    );
    assert_eq!(after, Attempt::Wrong { attempts_left: 4 });
    assert_eq!(
        container.cli(&["GET", &wrong_key(&container, 0xa1, DAY_MS)]),
        "1"
    );
}

#[tokio::test]
async fn the_wrong_guesses_of_a_window_are_not_counted_in_the_next() {
    let container = ValkeyContainer::start().await;
    let challenges = client(&container).code_challenges();
    // Four seconds, so that both guesses fall in the window just begun, however slow the
    // machine is.
    let one_a_window = Guesses {
        per_code: 5,
        wrong_per_window: 1,
        window: Duration::seconds(4),
    };
    store(&challenges, address(0xa1), code(0xc1)).await;
    let window = start_of_a_window(&container, 4000).await;

    let first = challenges
        .attempt(address(0xa1), code(0xee), one_a_window)
        .await
        .unwrap();
    let second = challenges
        .attempt(address(0xa1), code(0xee), one_a_window)
        .await
        .unwrap();
    let ttl: u64 = container
        .cli(&["PTTL", &wrong_key_of(0xa1, window)])
        .parse()
        .unwrap();
    let Attempt::Locked { retry_after } = second else {
        panic!("expected a lock, got {second:?}");
    };
    tokio::time::sleep(retry_after + StdDuration::from_millis(20)).await;
    let third = challenges
        .attempt(address(0xa1), code(0xee), one_a_window)
        .await
        .unwrap();

    assert_eq!(first, Attempt::Wrong { attempts_left: 4 });
    assert!(
        ttl > 0 && ttl <= 4000,
        "the count expires with its window: {ttl}"
    );
    assert!(retry_after <= StdDuration::from_secs(4), "{retry_after:?}");
    assert_eq!(
        third,
        Attempt::Wrong { attempts_left: 3 },
        "the lock spent no attempt"
    );
}

#[tokio::test]
async fn a_client_s_address_may_ask_for_sixty_codes_an_hour_before_any_email_address_counts() {
    let container = ValkeyContainer::start().await;
    let limits = ValkeySignInLimits::new(&client(&container)).unwrap();
    let client_address = peer("203.0.113.7");

    for byte in 0..60 {
        limits
            .code_request(client_address, &address(byte))
            .await
            .unwrap();
    }
    let refused = limits
        .code_request(client_address, &address(0xff))
        .await
        .unwrap_err();

    let wait = retry_after(refused);
    assert!(!wait.is_zero() && wait <= HOUR, "{wait:?}");
    assert_eq!(
        container.cli(&["KEYS", &format!("barras:rl:code_email_*:{}:*", hex(0xff))]),
        "",
        "a client over its own limit spends nothing of the address it names"
    );
}

#[tokio::test]
async fn an_email_address_may_ask_for_five_codes_an_hour_and_a_refusal_spends_none_of_its_day() {
    let container = ValkeyContainer::start().await;
    let limits = ValkeySignInLimits::new(&client(&container)).unwrap();

    let mut answers = Vec::new();
    for _ in 0..10 {
        answers.push(
            limits
                .code_request(peer("203.0.113.7"), &address(0xa1))
                .await,
        );
    }

    assert!(answers[..5].iter().all(Result::is_ok));
    for refused in answers.into_iter().skip(5) {
        let wait = retry_after(refused.unwrap_err());
        assert!(!wait.is_zero() && wait <= HOUR, "{wait:?}");
    }
    let day = valkey_now_ms(&container) / DAY_MS;
    assert_eq!(
        container.cli(&[
            "GET",
            &format!("barras:rl:code_email_day:{}:{day}", hex(0xa1))
        ]),
        "5"
    );
}

#[tokio::test]
async fn an_email_address_may_ask_for_ten_codes_a_day() {
    let container = ValkeyContainer::start().await;
    let limits = ValkeySignInLimits::new(&client(&container)).unwrap();
    // Nine codes asked for earlier in the day: the hour's limit would refuse them in one hour.
    let day = valkey_now_ms(&container) / DAY_MS;
    container.cli(&[
        "SET",
        &format!("barras:rl:code_email_day:{}:{day}", hex(0xa1)),
        "9",
    ]);

    let tenth = limits
        .code_request(peer("203.0.113.7"), &address(0xa1))
        .await;
    let eleventh = limits
        .code_request(peer("203.0.113.7"), &address(0xa1))
        .await;

    assert!(tenth.is_ok(), "{tenth:?}");
    let wait = retry_after(eleventh.unwrap_err());
    assert!(
        !wait.is_zero() && wait.as_millis() <= u128::from(DAY_MS),
        "{wait:?}"
    );
}

#[tokio::test]
async fn a_client_s_address_may_make_120_guesses_an_hour() {
    let container = ValkeyContainer::start().await;
    let limits = ValkeySignInLimits::new(&client(&container)).unwrap();

    for _ in 0..120 {
        limits.verify(peer("2001:db8::1")).await.unwrap();
    }
    let refused = limits.verify(peer("2001:db8::2")).await.unwrap_err();

    let wait = retry_after(refused);
    assert!(!wait.is_zero() && wait <= HOUR, "{wait:?}");
}

#[tokio::test]
async fn every_call_answers_sign_in_unavailable_while_valkey_cannot_be_reached() {
    let valkey =
        Valkey::new(&ValkeyUrl::parse(&format!("redis://127.0.0.1:{}", closed_port())).unwrap())
            .unwrap();
    let challenges = valkey.code_challenges();
    let limits = ValkeySignInLimits::new(&valkey).unwrap();
    let asking = address(0xa1);

    let (stored, attempted, asked, verified) = tokio::join!(
        challenges.store(address(0xa1), code(0xc1), consent(), Code::LIFETIME),
        challenges.attempt(address(0xa1), code(0xc1), Code::GUESSES),
        limits.code_request(peer("203.0.113.7"), &asking),
        limits.verify(peer("203.0.113.7")),
    );

    for error in [
        stored.unwrap_err(),
        attempted.unwrap_err(),
        asked.unwrap_err(),
        verified.unwrap_err(),
    ] {
        assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
        assert!(std::error::Error::source(&error).is_some());
    }
}

#[tokio::test]
async fn a_stored_nonce_is_consumed_once() {
    let container = ValkeyContainer::start().await;
    let nonces = client(&container).nonces();
    nonces.store(&nonce(0x4e), Nonce::LIFETIME).await.unwrap();

    assert!(nonces.consume(&nonce(0x4e)).await.unwrap());
    assert!(!nonces.consume(&nonce(0x4e)).await.unwrap());
    assert_eq!(container.cli(&["KEYS", "*"]), "");
}

#[tokio::test]
async fn a_nonce_is_kept_by_its_digest_for_ten_minutes() {
    let container = ValkeyContainer::start().await;
    let nonces = client(&container).nonces();

    nonces.store(&nonce(0x4e), Nonce::LIFETIME).await.unwrap();

    let key = nonce_key(0x4e);
    assert_eq!(container.cli(&["KEYS", "*"]), key);
    let ttl: u64 = container.cli(&["PTTL", &key]).parse().unwrap();
    assert!(ttl > 590_000 && ttl <= 600_000, "{ttl}");
}

#[tokio::test]
async fn a_nonce_past_its_lifetime_is_not_consumed() {
    let container = ValkeyContainer::start().await;
    let nonces = client(&container).nonces();
    nonces
        .store(&nonce(0x4e), Duration::milliseconds(100))
        .await
        .unwrap();
    nonces.store(&nonce(0x4f), Nonce::LIFETIME).await.unwrap();

    tokio::time::sleep(StdDuration::from_millis(200)).await;

    assert!(!nonces.consume(&nonce(0x4e)).await.unwrap());
    assert!(nonces.consume(&nonce(0x4f)).await.unwrap());
}

#[tokio::test]
async fn a_nonce_consumed_twenty_times_at_once_is_consumed_once() {
    let container = ValkeyContainer::start().await;
    let nonces = client(&container).nonces();
    nonces.store(&nonce(0x4e), Nonce::LIFETIME).await.unwrap();

    let consumed = consumes_at_once(&nonces, nonce(0x4e), 20).await;

    assert_eq!(
        consumed.iter().filter(|&&spent| spent).count(),
        1,
        "{consumed:?}"
    );
}

#[tokio::test]
async fn a_nonce_held_already_is_not_stored_again_nor_kept_longer() {
    // Two draws of 32 random bytes that meet within ten minutes mean the random source failed;
    // answering the nonce again would promise it past the expiry it keeps.
    let container = ValkeyContainer::start().await;
    let nonces = client(&container).nonces();
    nonces.store(&nonce(0x4e), Nonce::LIFETIME).await.unwrap();

    let error = nonces
        .store(&nonce(0x4e), Duration::hours(1))
        .await
        .unwrap_err();

    assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
    assert!(std::error::Error::source(&error).is_some());
    let ttl: u64 = container.cli(&["PTTL", &nonce_key(0x4e)]).parse().unwrap();
    assert!(ttl <= 600_000, "{ttl}");
}

#[tokio::test]
async fn a_paused_valkey_answers_sign_in_unavailable_within_a_second() {
    let container = ValkeyContainer::start().await;
    let nonces = client(&container).nonces();
    let (held, new) = (nonce(0x4e), nonce(0x4f));
    // The client connects on its first command, so the pause freezes a connection that is up.
    nonces.store(&held, Nonce::LIFETIME).await.unwrap();

    container.pause().await;
    let started = Instant::now();
    let (stored, consumed) =
        tokio::join!(nonces.store(&new, Nonce::LIFETIME), nonces.consume(&held),);
    let elapsed = started.elapsed();
    container.unpause().await;

    for error in [stored.unwrap_err(), consumed.unwrap_err()] {
        assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
        assert!(std::error::Error::source(&error).is_some());
    }
    assert!(elapsed < SECOND_AND_MARGIN, "{elapsed:?}");
}

fn ceremony_id(letter: char) -> CeremonyId {
    CeremonyId::parse(&letter.to_string().repeat(43)).unwrap()
}

fn ceremony_key(letter: char) -> String {
    format!("barras:auth:ceremony:{}", letter.to_string().repeat(43))
}

fn ceremony(kind: CeremonyKind, state: &str) -> Ceremony {
    Ceremony {
        kind,
        state: PasskeyState::new(state.to_owned()).unwrap(),
    }
}

fn sign_in() -> Ceremony {
    ceremony(CeremonyKind::SignIn, r#"{"challenge":"sign-in"}"#)
}

/// `count` takes of `id`, sent at once.
async fn takes_at_once(
    ceremonies: &ValkeyCeremonies,
    id: CeremonyId,
    count: usize,
) -> Vec<Option<Ceremony>> {
    let mut takes = JoinSet::new();
    for _ in 0..count {
        let (ceremonies, id) = (ceremonies.clone(), id.clone());
        takes.spawn(async move { ceremonies.take(&id).await.unwrap() });
    }
    takes.join_all().await
}

#[tokio::test]
async fn a_stored_ceremony_of_either_kind_is_taken_once() {
    let container = ValkeyContainer::start().await;
    let ceremonies = client(&container).ceremonies();
    let registration = ceremony(
        CeremonyKind::Registration(UserId::generate()),
        r#"{"challenge":"registration"}"#,
    );
    let (registering, signing_in) = (ceremony_id('r'), ceremony_id('s'));
    ceremonies
        .store(&registering, &registration, CEREMONY_LIFETIME)
        .await
        .unwrap();
    ceremonies
        .store(&signing_in, &sign_in(), CEREMONY_LIFETIME)
        .await
        .unwrap();

    assert_eq!(
        ceremonies.take(&registering).await.unwrap(),
        Some(registration)
    );
    assert_eq!(ceremonies.take(&signing_in).await.unwrap(), Some(sign_in()));
    assert_eq!(ceremonies.take(&registering).await.unwrap(), None);
    assert_eq!(ceremonies.take(&signing_in).await.unwrap(), None);
    assert_eq!(container.cli(&["KEYS", "*"]), "");
}

#[tokio::test]
async fn a_ceremony_is_kept_by_its_id_for_five_minutes() {
    let container = ValkeyContainer::start().await;
    let ceremonies = client(&container).ceremonies();

    ceremonies
        .store(&ceremony_id('c'), &sign_in(), CEREMONY_LIFETIME)
        .await
        .unwrap();

    let key = ceremony_key('c');
    assert_eq!(container.cli(&["KEYS", "*"]), key);
    let ttl: u64 = container.cli(&["PTTL", &key]).parse().unwrap();
    assert!(ttl > 290_000 && ttl <= 300_000, "{ttl}");
}

#[tokio::test]
async fn a_ceremony_past_its_lifetime_is_not_taken() {
    let container = ValkeyContainer::start().await;
    let ceremonies = client(&container).ceremonies();
    ceremonies
        .store(&ceremony_id('e'), &sign_in(), Duration::milliseconds(100))
        .await
        .unwrap();
    ceremonies
        .store(&ceremony_id('l'), &sign_in(), CEREMONY_LIFETIME)
        .await
        .unwrap();

    tokio::time::sleep(StdDuration::from_millis(200)).await;

    assert_eq!(ceremonies.take(&ceremony_id('e')).await.unwrap(), None);
    assert_eq!(
        ceremonies.take(&ceremony_id('l')).await.unwrap(),
        Some(sign_in())
    );
}

#[tokio::test]
async fn a_ceremony_taken_twenty_times_at_once_is_taken_once() {
    let container = ValkeyContainer::start().await;
    let ceremonies = client(&container).ceremonies();
    ceremonies
        .store(&ceremony_id('c'), &sign_in(), CEREMONY_LIFETIME)
        .await
        .unwrap();

    let taken = takes_at_once(&ceremonies, ceremony_id('c'), 20).await;

    assert_eq!(taken.iter().flatten().count(), 1, "{taken:?}");
}

#[tokio::test]
async fn a_ceremony_id_held_already_is_refused_and_the_first_ceremony_stays() {
    // Two draws of 32 random bytes that meet within five minutes mean the random source failed.
    let container = ValkeyContainer::start().await;
    let ceremonies = client(&container).ceremonies();
    let other = ceremony(
        CeremonyKind::Registration(UserId::generate()),
        r#"{"challenge":"other"}"#,
    );
    ceremonies
        .store(&ceremony_id('c'), &sign_in(), CEREMONY_LIFETIME)
        .await
        .unwrap();

    let error = ceremonies
        .store(&ceremony_id('c'), &other, Duration::hours(1))
        .await
        .unwrap_err();

    assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
    assert!(std::error::Error::source(&error).is_some());
    let ttl: u64 = container
        .cli(&["PTTL", &ceremony_key('c')])
        .parse()
        .unwrap();
    assert!(ttl <= 300_000, "{ttl}");
    assert_eq!(
        ceremonies.take(&ceremony_id('c')).await.unwrap(),
        Some(sign_in())
    );
}

#[tokio::test]
async fn a_value_that_is_not_a_ceremony_answers_sign_in_unavailable_and_is_spent() {
    let container = ValkeyContainer::start().await;
    let ceremonies = client(&container).ceremonies();

    // Each value carries a mark that no sentence of the adapter holds, so that a quote shows.
    for (letter, value) in [
        ('j', "plain-text-zq"),
        ('k', r#"{"kind":"login-zq","state":"held-zq"}"#),
    ] {
        container.cli(&["SET", &ceremony_key(letter), value]);

        let error = ceremonies.take(&ceremony_id(letter)).await.unwrap_err();

        assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
        let source = std::error::Error::source(&error).unwrap();
        let told = format!("{error} {source} {source:?}");
        assert!(!told.contains("zq"), "{told}");
    }
    assert_eq!(container.cli(&["KEYS", "*"]), "");
}

#[tokio::test]
async fn a_paused_valkey_answers_sign_in_unavailable_to_a_ceremony_within_a_second() {
    let container = ValkeyContainer::start().await;
    let ceremonies = client(&container).ceremonies();
    let (held, new, ceremony) = (ceremony_id('h'), ceremony_id('n'), sign_in());
    // The client connects on its first command, so the pause freezes a connection that is up.
    ceremonies
        .store(&held, &ceremony, CEREMONY_LIFETIME)
        .await
        .unwrap();

    container.pause().await;
    let started = Instant::now();
    let (stored, taken) = tokio::join!(
        ceremonies.store(&new, &ceremony, CEREMONY_LIFETIME),
        ceremonies.take(&held),
    );
    let elapsed = started.elapsed();
    container.unpause().await;

    for error in [stored.unwrap_err(), taken.unwrap_err()] {
        assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
        assert!(std::error::Error::source(&error).is_some());
    }
    assert!(elapsed < SECOND_AND_MARGIN, "{elapsed:?}");
}
