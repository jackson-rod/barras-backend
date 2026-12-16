use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_crypto::testing::TestKeys;
use barras_adapter_crypto::{IdTokens, PublishedKey};
use barras_adapter_http::Metrics;
use barras_adapter_providers::{
    ClientSettings, JsonWebKey, KeySetSource, KeySetUrl, ProviderMetrics, UserAgent,
};
use barras_identity::domain::digests::NonceDigest;
use barras_identity::domain::id_token::IdToken;
use barras_identity::domain::provider::Provider;
use barras_identity::ports::IdTokenVerifier;
use barras_kernel::AppError as _;
use barras_testkit::RecordedSource;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::Semaphore;
use tokio::time::{Instant, sleep, timeout};

use super::{FetchKeySet, KeySetRefresher, KeySets, Nudges, published};
use crate::SERVICE;
use crate::tests::support::{logged, settle};

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);
const APPLE_AUDIENCE: &str = "co.barras.app";
const GOOGLE_AUDIENCE: &str = "123-ios.apps.googleusercontent.com";

/// What the fake source answers to one fetch.
#[derive(Clone)]
enum Answer {
    /// The test key, which verifies the tests' tokens.
    TestKey,
    /// The test key, after a fetch that takes this long.
    TestKeyAfter(Duration),
    /// A set the verifier can use no key of.
    NoUsableKey,
    Fails(&'static str),
    /// A fetch that never ends.
    Hangs,
    Panics,
}

/// A key set's source that answers each fetch by its script, its last answer again once the
/// script is spent, and notes when each fetch started.
struct FakeSource {
    script: Vec<Answer>,
    keys: Arc<TestKeys>,
    start: Instant,
    fetches: Mutex<Vec<Duration>>,
    started: Semaphore,
    in_flight: Arc<()>,
}

impl FakeSource {
    fn new(keys: &Arc<TestKeys>, script: &[Answer]) -> Arc<Self> {
        Arc::new(Self {
            script: script.to_vec(),
            keys: Arc::clone(keys),
            start: Instant::now(),
            fetches: Mutex::default(),
            started: Semaphore::new(0),
            in_flight: Arc::new(()),
        })
    }

    /// When each fetch started, from the source's making.
    fn fetches(&self) -> Vec<Duration> {
        self.fetches.lock().unwrap().clone()
    }
}

#[async_trait]
impl FetchKeySet for FakeSource {
    async fn fetch(&self) -> Result<Vec<PublishedKey>, &'static str> {
        let _in_flight = Arc::clone(&self.in_flight);
        let answer = {
            let mut fetches = self.fetches.lock().unwrap();
            fetches.push(self.start.elapsed());
            self.script[fetches.len().min(self.script.len()) - 1].clone()
        };
        self.started.add_permits(1);
        match answer {
            Answer::TestKey => Ok(vec![self.keys.id_token_key()]),
            Answer::TestKeyAfter(duration) => {
                sleep(duration).await;
                Ok(vec![self.keys.id_token_key()])
            }
            Answer::NoUsableKey => Ok(vec![PublishedKey {
                kty: Some("EC".into()),
                ..self.keys.id_token_key()
            }]),
            Answer::Fails(code) => Err(code),
            Answer::Hangs => std::future::pending().await,
            Answer::Panics => panic!("the fake source failed"),
        }
    }
}

/// A refresher over two fake sources, and the verifier it loads.
struct Harness {
    refresher: KeySetRefresher,
    id_tokens: Arc<IdTokens>,
    keys: Arc<TestKeys>,
    apple: Arc<FakeSource>,
    google: Arc<FakeSource>,
}

impl Harness {
    fn start(apple: &[Answer], google: &[Answer]) -> Self {
        let keys = Arc::new(TestKeys::generate());
        let nudges = Arc::new(Nudges::default());
        let id_tokens = Arc::new(IdTokens::new(
            &[APPLE_AUDIENCE.into()],
            &[GOOGLE_AUDIENCE.into()],
            Arc::clone(&nudges) as _,
        ));
        let apple = FakeSource::new(&keys, apple);
        let google = FakeSource::new(&keys, google);
        let refresher = KeySetRefresher::spawn(KeySets {
            id_tokens: Arc::clone(&id_tokens),
            nudges,
            apple: Arc::clone(&apple) as _,
            google: Arc::clone(&google) as _,
        });
        Self {
            refresher,
            id_tokens,
            keys,
            apple,
            google,
        }
    }

    /// How the verifier judges a token of `provider` signed by the test key under `kid`.
    fn verify(&self, provider: Provider, kid: &str) -> Result<(), &'static str> {
        let header = json!({ "alg": "RS256", "typ": "JWT", "kid": kid });
        let token = self
            .keys
            .sign_id_token_with_header(&header, &claims(provider));
        self.id_tokens
            .verify(provider, &IdToken::parse(&token).unwrap(), &nonce(), now())
            .map(|_| ())
            .map_err(|error| error.code())
    }
}

// Far from the system's clock: the verifier judges a token at the time it is given.
fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_000_000_000).unwrap()
}

fn nonce() -> NonceDigest {
    NonceDigest::from_bytes([0xab; 32])
}

fn claims(provider: Provider) -> Value {
    let (issuer, audience) = match provider {
        Provider::Apple => ("https://appleid.apple.com", APPLE_AUDIENCE),
        Provider::Google => ("https://accounts.google.com", GOOGLE_AUDIENCE),
    };
    let iat = now().unix_timestamp();
    json!({
        "iss": issuer,
        "aud": audience,
        "sub": "001234.abcdef",
        "iat": iat,
        "exp": iat + 600,
        "nonce": nonce().to_hex(),
        "email": "ana@example.com",
        "email_verified": true,
    })
}

const KID: &str = barras_adapter_crypto::testing::ID_TOKEN_KID;

#[tokio::test(start_paused = true)]
async fn each_provider_s_set_is_fetched_at_start_and_loaded() {
    let harness = Harness::start(&[Answer::TestKey], &[Answer::TestKey]);
    assert_eq!(
        harness.verify(Provider::Apple, KID),
        Err("SIGN_IN_UNAVAILABLE")
    );

    settle().await;

    assert_eq!(harness.apple.fetches(), [Duration::ZERO]);
    assert_eq!(harness.google.fetches(), [Duration::ZERO]);
    assert_eq!(harness.verify(Provider::Apple, KID), Ok(()));
    assert_eq!(harness.verify(Provider::Google, KID), Ok(()));
    harness.refresher.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_failure_before_the_first_load_is_tried_again_each_minute_until_one_loads() {
    let script = [
        Answer::Fails("PROVIDER_UNAVAILABLE"),
        Answer::NoUsableKey,
        Answer::TestKey,
    ];
    let harness = Harness::start(&script, &[Answer::Hangs]);

    sleep(10 * MINUTE).await;

    assert_eq!(
        harness.apple.fetches(),
        [Duration::ZERO, MINUTE, 2 * MINUTE]
    );
    assert_eq!(harness.verify(Provider::Apple, KID), Ok(()));
    harness.refresher.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_loaded_set_is_fetched_again_every_6_hours() {
    let harness = Harness::start(&[Answer::TestKey], &[Answer::TestKey]);

    sleep(13 * HOUR).await;

    let expected = [Duration::ZERO, 6 * HOUR, 12 * HOUR];
    assert_eq!(harness.apple.fetches(), expected);
    assert_eq!(harness.google.fetches(), expected);
    harness.refresher.stop().await;
}

#[test]
fn a_failure_after_a_load_keeps_the_set_and_is_logged_by_its_provider_and_code_alone() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();
    let script = [
        Answer::TestKey,
        Answer::Fails("PROVIDER_TIMEOUT"),
        Answer::NoUsableKey,
    ];

    let (harness, text, lines) = runtime.block_on(logged(async {
        let harness = Harness::start(&script, &[Answer::Hangs]);
        settle().await;
        sleep(6 * HOUR + MINUTE).await;
        assert_eq!(harness.verify(Provider::Apple, KID), Ok(()));
        sleep(6 * HOUR).await;
        harness
    }));

    assert_eq!(
        harness.apple.fetches(),
        [Duration::ZERO, 6 * HOUR, 12 * HOUR]
    );
    assert_eq!(harness.verify(Provider::Apple, KID), Ok(()));
    let failures: Vec<_> = lines.iter().map(|line| line["fields"].clone()).collect();
    assert_eq!(
        failures,
        [
            json!({ "message": "a key set was not fetched", "provider": "apple", "code": "PROVIDER_TIMEOUT" }),
            json!({ "message": "a key set was not fetched", "provider": "apple", "code": "KEY_SET_NO_USABLE_KEY" }),
        ]
    );
    assert!(lines.iter().all(|line| line["level"] == "WARN"), "{text}");
    runtime.block_on(harness.refresher.stop());
}

#[tokio::test(start_paused = true)]
async fn the_nudges_of_one_minute_make_one_fetch_of_their_provider_s_set() {
    let harness = Harness::start(&[Answer::TestKey], &[Answer::TestKey]);
    sleep(2 * MINUTE).await;

    for _ in 0..5 {
        assert_eq!(
            harness.verify(Provider::Apple, "rotated"),
            Err("ID_TOKEN_INVALID")
        );
    }
    sleep(10 * MINUTE).await;
    assert_eq!(
        harness.verify(Provider::Apple, "rotated"),
        Err("ID_TOKEN_INVALID")
    );
    sleep(10 * MINUTE).await;

    assert_eq!(
        harness.apple.fetches(),
        [Duration::ZERO, 2 * MINUTE, 12 * MINUTE]
    );
    assert_eq!(harness.google.fetches(), [Duration::ZERO]);
    harness.refresher.stop().await;
}

#[tokio::test(start_paused = true)]
async fn the_nudges_within_the_minute_after_a_fetch_make_one_fetch_once_the_minute_ends() {
    let harness = Harness::start(&[Answer::TestKey], &[Answer::Hangs]);
    settle().await;

    assert_eq!(
        harness.verify(Provider::Apple, "rotated"),
        Err("ID_TOKEN_INVALID")
    );
    sleep(MINUTE / 2).await;
    assert_eq!(
        harness.verify(Provider::Apple, "rotated"),
        Err("ID_TOKEN_INVALID")
    );
    sleep(10 * MINUTE).await;

    assert_eq!(harness.apple.fetches(), [Duration::ZERO, MINUTE]);
    harness.refresher.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_nudge_during_a_fetch_is_answered_by_that_fetch() {
    let fetch = Duration::from_secs(10);
    let harness = Harness::start(
        &[Answer::TestKey, Answer::TestKeyAfter(fetch)],
        &[Answer::Hangs],
    );
    sleep(2 * MINUTE).await;
    assert_eq!(
        harness.verify(Provider::Apple, "rotated"),
        Err("ID_TOKEN_INVALID")
    );
    sleep(fetch / 2).await;

    assert_eq!(
        harness.verify(Provider::Apple, "rotated"),
        Err("ID_TOKEN_INVALID")
    );
    sleep(10 * MINUTE).await;

    assert_eq!(harness.apple.fetches(), [Duration::ZERO, 2 * MINUTE]);
    harness.refresher.stop().await;
}

#[test]
fn stop_ends_the_tasks_during_a_fetch_and_logs_nothing() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();

    let (harness, text, _) = runtime.block_on(logged(async {
        let harness = Harness::start(&[Answer::Hangs], &[Answer::Hangs]);
        harness.apple.started.acquire().await.unwrap().forget();
        harness.google.started.acquire().await.unwrap().forget();
        let Harness {
            refresher,
            apple,
            google,
            ..
        } = harness;
        timeout(MINUTE, refresher.stop()).await.unwrap();
        (apple, google)
    }));

    let (apple, google) = harness;
    assert_eq!(Arc::strong_count(&apple.in_flight), 1);
    assert_eq!(Arc::strong_count(&google.in_flight), 1);
    assert_eq!(text, "");
}

#[test]
fn a_refresher_dropped_without_stop_ends_its_tasks() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();

    let (apple, google) = runtime.block_on(async {
        let harness = Harness::start(&[Answer::Hangs], &[Answer::Hangs]);
        harness.apple.started.acquire().await.unwrap().forget();
        harness.google.started.acquire().await.unwrap().forget();
        let Harness {
            refresher,
            apple,
            google,
            ..
        } = harness;
        drop(refresher);
        settle().await;
        (apple, google)
    });

    assert_eq!(Arc::strong_count(&apple.in_flight), 1);
    assert_eq!(Arc::strong_count(&google.in_flight), 1);
}

#[test]
fn a_task_that_panics_is_logged_when_the_refresher_stops() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();

    let ((), _, lines) = runtime.block_on(logged(async {
        let harness = Harness::start(&[Answer::Panics], &[Answer::Hangs]);
        settle().await;
        harness.refresher.stop().await;
    }));

    let messages: Vec<_> = lines
        .iter()
        .map(|line| &line["fields"]["message"])
        .collect();
    assert_eq!(messages, ["a key set's refresher ended in a panic"]);
}

#[test]
fn a_published_key_keeps_every_member_as_given() {
    let key = JsonWebKey {
        kty: Some("RSA".into()),
        kid: Some("kid-1".into()),
        alg: Some("RS256".into()),
        usage: Some("sig".into()),
        n: Some("modulus".into()),
        e: Some("AQAB".into()),
    };

    assert_eq!(
        published(key),
        PublishedKey {
            kty: Some("RSA".into()),
            kid: Some("kid-1".into()),
            alg: Some("RS256".into()),
            usage: Some("sig".into()),
            n: Some("modulus".into()),
            e: Some("AQAB".into()),
        }
    );
}

/// Apple's recorded set, from the providers adapter's contract tests.
const APPLE_FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/adapters/providers/tests/fixtures/apple_keys"
);

#[tokio::test]
async fn the_binary_s_source_answers_every_key_of_its_set_as_published() {
    let recorded = RecordedSource::start(format!("{APPLE_FIXTURES}/success.json")).await;
    let metrics = Metrics::new(SERVICE).unwrap();
    let source = KeySetSource::apple(
        KeySetUrl::parse(&format!("{}/auth/keys", recorded.url()))
            .unwrap()
            .url(),
        &UserAgent::new(SERVICE.name, SERVICE.version).unwrap(),
        ClientSettings::default(),
        &ProviderMetrics::register(metrics.registry()).unwrap(),
    )
    .unwrap();

    let keys = FetchKeySet::fetch(&source).await.unwrap();

    // Read member by member as plain JSON, apart from the adapter's own reading.
    let text = std::fs::read_to_string(format!("{APPLE_FIXTURES}/keys.json")).unwrap();
    let document: Value = serde_json::from_str(&text).unwrap();
    let expected: Vec<_> = document["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| {
            let member = |name: &str| key.get(name).and_then(Value::as_str).map(str::to_owned);
            PublishedKey {
                kty: member("kty"),
                kid: member("kid"),
                alg: member("alg"),
                usage: member("use"),
                n: member("n"),
                e: member("e"),
            }
        })
        .collect();
    assert!(expected.len() > 1, "{expected:?}");
    assert_eq!(keys, expected);
}
