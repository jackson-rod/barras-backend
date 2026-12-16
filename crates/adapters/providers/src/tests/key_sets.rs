//! The key sets' contract tests (BAR-16 plan, task 4): each source against recorded sources, each
//! answering from a recording in `tests/fixtures/apple_keys/` or `tests/fixtures/google_keys/`.
//! The providers' real sets were captured by hand; the other recordings were written by hand. A
//! recorded source needs no Docker, so these run in `just test`.

use std::fs;

use barras_testkit::RecordedSource;
use prometheus::Registry;
use serde_json::Value;
use url::Url;

use super::attempts;
use crate::{
    BuildError, ClientSettings, JsonWebKey, KeySetSource, KeySetUrl, KeySetUrlError,
    ProviderMetrics, PublishedKeys, UserAgent,
};

/// One provider's key set, as the tests reach it.
struct Provider {
    /// Its name, which labels its metrics and names its fixtures' folder.
    name: &'static str,
    /// The path of its set, as its real URL has it.
    path: &'static str,
    /// `KeySetSource::apple` or `KeySetSource::google`.
    build:
        fn(&Url, &UserAgent, ClientSettings, &ProviderMetrics) -> Result<KeySetSource, BuildError>,
}

const APPLE: Provider = Provider {
    name: "apple_keys",
    path: "/auth/keys",
    build: KeySetSource::apple,
};

const GOOGLE: Provider = Provider {
    name: "google_keys",
    path: "/oauth2/v3/certs",
    build: KeySetSource::google,
};

impl Provider {
    /// The file `file` of its fixtures.
    fn fixture(&self, file: &str) -> String {
        format!(
            "{}/tests/fixtures/{}/{file}",
            env!("CARGO_MANIFEST_DIR"),
            self.name
        )
    }

    /// The source answering its recording `recording`.
    async fn recorded(&self, recording: &str) -> RecordedSource {
        RecordedSource::start(self.fixture(&format!("{recording}.json"))).await
    }

    /// Its source of the set at `url`, its metrics in `registry`.
    fn source_at(&self, url: &str, registry: &Registry) -> KeySetSource {
        let metrics = ProviderMetrics::register(registry).unwrap();
        (self.build)(
            &Url::parse(url).unwrap(),
            &user_agent(),
            ClientSettings::default(),
            &metrics,
        )
        .unwrap()
    }

    /// Its source of the set that `source` serves at its path.
    fn source_of(&self, source: &RecordedSource, registry: &Registry) -> KeySetSource {
        self.source_at(&format!("{}{}", source.url(), self.path), registry)
    }

    /// The keys of the body `file` of its fixtures, read member by member as plain JSON, apart
    /// from the adapter's own reading.
    fn keys_in(&self, file: &str) -> PublishedKeys {
        let text = fs::read_to_string(self.fixture(file)).unwrap();
        let document: Value = serde_json::from_str(&text).unwrap();
        let member = |key: &Value, name: &str| key.get(name).and_then(Value::as_str).map(owned);
        PublishedKeys {
            keys: document["keys"]
                .as_array()
                .unwrap()
                .iter()
                .map(|key| JsonWebKey {
                    kty: member(key, "kty"),
                    kid: member(key, "kid"),
                    alg: member(key, "alg"),
                    usage: member(key, "use"),
                    n: member(key, "n"),
                    e: member(key, "e"),
                })
                .collect(),
        }
    }
}

fn user_agent() -> UserAgent {
    UserAgent::new("barras-test", "1.2.3").unwrap()
}

fn owned(value: &str) -> String {
    value.to_owned()
}

fn some(value: &str) -> Option<String> {
    Some(owned(value))
}

/// Fetches `provider`'s real set from its recording, and checks that every key of it came with
/// every member, the `kid`s being `kids`.
async fn reads_whole(provider: &Provider, kids: &[&str]) {
    let source = provider.recorded("success").await;
    let registry = Registry::new();

    let keys = provider
        .source_of(&source, &registry)
        .fetch()
        .await
        .unwrap();

    let read: Vec<Option<&str>> = keys.keys.iter().map(|key| key.kid.as_deref()).collect();
    let expected: Vec<Option<&str>> = kids.iter().copied().map(Some).collect();
    assert_eq!(read, expected);
    for key in &keys.keys {
        assert_eq!(key.kty.as_deref(), Some("RSA"));
        assert_eq!(key.alg.as_deref(), Some("RS256"));
        assert_eq!(key.usage.as_deref(), Some("sig"));
        assert_eq!(key.e.as_deref(), Some("AQAB"));
        assert!(key.n.as_ref().is_some_and(|n| !n.is_empty()));
    }
    assert_eq!(keys, provider.keys_in("keys.json"));
    assert_eq!(attempts(&registry, provider.name), ["succeeded 1"]);
}

#[tokio::test]
async fn apple_s_real_set_reads_whole() {
    reads_whole(&APPLE, &["8nTlO3M2Bk", "GNCf4J83Oh", "nP41CGTvOz"]).await;
}

#[tokio::test]
async fn google_s_real_set_reads_whole() {
    reads_whole(
        &GOOGLE,
        &[
            "943a3a5d7d919625a454e489b75c29adab57acba",
            "9e7b714e8bfb4ef03bac2570eb322bfb7d686ee9",
        ],
    )
    .await;
}

#[tokio::test]
async fn foreign_keys_come_through_beside_the_rsa_ones_for_the_verifier_to_skip() {
    let source = APPLE.recorded("foreign_keys").await;
    let registry = Registry::new();

    let keys = APPLE.source_of(&source, &registry).fetch().await.unwrap();

    let rsa = |kid: &str, usage: &str, alg: &str, n: &str| JsonWebKey {
        kty: some("RSA"),
        kid: some(kid),
        alg: some(alg),
        usage: some(usage),
        n: some(n),
        e: some("AQAB"),
    };
    let other_kind = |kty: &str, kid: &str, alg: Option<String>| JsonWebKey {
        kty: some(kty),
        kid: some(kid),
        alg,
        usage: some("sig"),
        ..JsonWebKey::default()
    };
    assert_eq!(
        keys.keys,
        [
            rsa("rs256-key", "sig", "RS256", "rs256-modulus"),
            other_kind("OKP", "ed448-key", some("EdDSA")),
            other_kind("EC", "p521-key", some("ES512")),
            rsa("rs512-key", "sig", "RS512", "rs512-modulus"),
            rsa(
                "encryption-key",
                "enc",
                "RSA-OAEP-256",
                "encryption-modulus"
            ),
            other_kind("QUANTUM", "unknown-kind", None),
            JsonWebKey {
                kty: some("RSA"),
                n: some("anonymous-modulus"),
                e: some("AQAB"),
                ..JsonWebKey::default()
            },
            JsonWebKey {
                kty: some("RSA"),
                kid: some("bare-key"),
                n: some("bare-modulus"),
                e: some("AQAB"),
                ..JsonWebKey::default()
            },
        ]
    );
    assert_eq!(attempts(&registry, "apple_keys"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_5xx_is_asked_again_and_the_set_after_it_read() {
    let source = GOOGLE.recorded("unavailable_then_success").await;
    let registry = Registry::new();

    let keys = GOOGLE.source_of(&source, &registry).fetch().await.unwrap();

    assert_eq!(keys, GOOGLE.keys_in("keys.json"));
    assert_eq!(
        attempts(&registry, "google_keys"),
        ["succeeded 1", "unavailable 1"]
    );
}

#[tokio::test]
async fn a_body_that_is_not_a_key_set_is_an_unexpected_response_at_once() {
    let source = GOOGLE.recorded("not_a_key_set").await;
    let registry = Registry::new();
    let keys = GOOGLE.source_of(&source, &registry);

    // A lone key, `keys` that is not a list, and a `kid` that is not a string, in that order.
    for _ in 0..3 {
        let error = keys.fetch().await.unwrap_err();

        assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    }
    assert_eq!(
        attempts(&registry, "google_keys"),
        ["unexpected_response 3"]
    );
}

#[test]
fn an_http_url_on_another_host_is_refused_when_the_source_is_built() {
    for (provider, url) in [
        (APPLE, "http://appleid.apple.com/auth/keys"),
        (GOOGLE, "http://www.googleapis.com/oauth2/v3/certs"),
    ] {
        let metrics = ProviderMetrics::register(&Registry::new()).unwrap();

        let built = (provider.build)(
            &Url::parse(url).unwrap(),
            &user_agent(),
            ClientSettings::default(),
            &metrics,
        );

        assert!(
            matches!(built, Err(BuildError::BaseUrl { provider: name }) if name == provider.name),
            "{url}: {built:?}"
        );
    }
}

#[test]
fn a_key_set_url_is_https_or_http_on_a_loopback_host() {
    for text in [
        "https://appleid.apple.com/auth/keys",
        "https://www.googleapis.com/oauth2/v3/certs",
        "http://127.0.0.1:9/keys",
        "http://localhost:9/keys",
        "http://[::1]:9/keys",
    ] {
        let url = KeySetUrl::parse(text).unwrap();

        assert_eq!(url.url().as_str(), text);
    }
}

#[test]
fn a_key_set_url_of_another_shape_is_refused_by_a_sentence_that_quotes_none_of_it() {
    for (text, refused, sentence) in [
        ("", KeySetUrlError::NotAUrl, "it is not a URL"),
        ("s3cr3t", KeySetUrlError::NotAUrl, "it is not a URL"),
        (
            "http://appleid.apple.com/s3cr3t",
            KeySetUrlError::NotHttps,
            "it is not https, nor http on a loopback host",
        ),
        (
            "ftp://127.0.0.1/s3cr3t",
            KeySetUrlError::NotHttps,
            "it is not https, nor http on a loopback host",
        ),
    ] {
        let error = KeySetUrl::parse(text).err();

        assert_eq!(error, Some(refused), "{text}");
        assert_eq!(refused.to_string(), sentence);
    }
}

#[test]
fn a_key_set_url_shows_its_host_alone() {
    let url = KeySetUrl::parse("https://user:s3cr3t@www.googleapis.com/k3y?token=s3cr3t").unwrap();

    assert_eq!(
        format!("{url:?}"),
        r#"KeySetUrl { host: "www.googleapis.com", .. }"#
    );
}

#[test]
fn its_debug_names_the_provider_and_the_host_alone() {
    let source = GOOGLE.source_at(
        "https://user:s3cr3t@www.googleapis.com/k3y-s3cr3t/?token=s3cr3t",
        &Registry::new(),
    );

    assert_eq!(
        format!("{source:?}"),
        r#"KeySetSource { provider: "google_keys", host: "www.googleapis.com", .. }"#
    );
}

#[test]
fn each_source_declares_its_provider_s_attribution() {
    let apple = APPLE.source_at("https://appleid.apple.com/auth/keys", &Registry::new());
    let google = GOOGLE.source_at(
        "https://www.googleapis.com/oauth2/v3/certs",
        &Registry::new(),
    );

    assert_eq!(apple.attribution().source, "Apple");
    assert_eq!(google.attribution().source, "Google");
}
