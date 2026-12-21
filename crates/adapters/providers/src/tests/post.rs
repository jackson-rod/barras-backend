//! The contract tests of the template's POST (BAR-31 plan S5, S7): the client against recorded
//! sources whose recordings name the body and the headers each request must carry, so that one
//! with another body or another token finds no answer and fails the test. A POST is made again
//! only when the provider cannot have taken it.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use barras_testkit::{RecordedSource, closed_port};
use prometheus::Registry;
use serde_json::{Value, json};
use url::Url;

use super::attempts;
use crate::sample::{SampleDocument, SampleItem};
use crate::{
    BearerToken, ClientSettings, ProviderClient, ProviderError, ProviderMetrics, UserAgent,
};

/// The source answering the recording `name` of the sample's fixtures.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/sample/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

/// A client of the provider `sample`, with `settings`, its metrics in `registry`.
fn client(settings: ClientSettings, registry: &Registry) -> ProviderClient {
    let metrics = ProviderMetrics::register(registry).unwrap();
    let user_agent = UserAgent::new("barras-test", "1.2.3").unwrap();
    ProviderClient::new("sample", &user_agent, settings, &metrics).unwrap()
}

/// The path the recordings name, on the source at `base`.
fn push_url(base: &str) -> Url {
    Url::parse(base).unwrap().join("/v1/push").unwrap()
}

/// The token the recordings name, a made-up one.
fn robot_token() -> BearerToken {
    BearerToken::new("test-robot-token".to_owned()).unwrap()
}

/// The body the recordings name, its members in another order than theirs.
fn recorded_body() -> Value {
    json!({ "badge": 1, "to": ["a", "b"] })
}

/// Posts `body` with `token` to the source at `base`.
async fn post(
    base: &str,
    token: &BearerToken,
    body: &impl serde::Serialize,
    settings: ClientSettings,
    registry: &Registry,
) -> Result<SampleDocument, ProviderError> {
    client(settings, registry)
        .post_json(&push_url(base), token, body)
        .await
}

/// The document of `items.json`.
fn recorded_document() -> SampleDocument {
    SampleDocument {
        items: vec![
            SampleItem {
                id: "a".to_owned(),
                value: 1,
            },
            SampleItem {
                id: "b".to_owned(),
                value: -2,
            },
        ],
    }
}

#[tokio::test]
async fn a_post_carries_its_body_and_its_bearer_token_and_reads_the_answer() {
    let source = recorded("post_success").await;
    let registry = Registry::new();

    let document = post(
        &source.url(),
        &robot_token(),
        &recorded_body(),
        ClientSettings::default(),
        &registry,
    )
    .await
    .unwrap();

    assert_eq!(document, recorded_document());
    assert_eq!(attempts(&registry, "sample"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_5xx_to_a_post_is_tried_again_with_the_same_body() {
    let source = recorded("post_unavailable_then_success").await;
    let registry = Registry::new();

    let document = post(
        &source.url(),
        &robot_token(),
        &recorded_body(),
        ClientSettings::default(),
        &registry,
    )
    .await
    .unwrap();

    assert_eq!(document, recorded_document());
    assert_eq!(
        attempts(&registry, "sample"),
        ["succeeded 1", "unavailable 1"]
    );
}

#[tokio::test]
async fn a_429_to_a_post_is_tried_again_once_its_retry_after_has_passed() {
    let source = recorded("post_rate_limited_then_success").await;
    let registry = Registry::new();
    let started = Instant::now();

    let document = post(
        &source.url(),
        &robot_token(),
        &recorded_body(),
        ClientSettings::default(),
        &registry,
    )
    .await
    .unwrap();

    assert_eq!(document, recorded_document());
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert_eq!(
        attempts(&registry, "sample"),
        ["rate_limited 1", "succeeded 1"]
    );
}

#[tokio::test]
async fn a_post_whose_answer_comes_after_the_timeout_is_tried_once_alone() {
    let source = recorded("post_slow").await;
    let registry = Registry::new();
    let settings = ClientSettings {
        request_timeout: Duration::from_millis(200),
        ..ClientSettings::default()
    };

    let error = post(
        &source.url(),
        &robot_token(),
        &recorded_body(),
        settings,
        &registry,
    )
    .await
    .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_TIMEOUT");
    assert_eq!(attempts(&registry, "sample"), ["timeout 1"]);
}

#[tokio::test]
async fn a_post_that_finds_no_connection_is_tried_three_times() {
    let registry = Registry::new();
    let base = format!("http://127.0.0.1:{}/", closed_port());

    let error = post(
        &base,
        &robot_token(),
        &recorded_body(),
        ClientSettings::default(),
        &registry,
    )
    .await
    .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    assert_eq!(attempts(&registry, "sample"), ["unavailable 3"]);
}

#[tokio::test]
#[should_panic(expected = "Verifications failed")]
async fn a_post_with_another_body_finds_no_answer() {
    let source = recorded("post_success").await;
    let registry = Registry::new();

    let error = post(
        &source.url(),
        &robot_token(),
        &json!({ "badge": 1, "to": ["a"] }),
        ClientSettings::default(),
        &registry,
    )
    .await
    .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_REJECTED");
    assert_eq!(attempts(&registry, "sample"), ["rejected 1"]);
    drop(source);
}

#[tokio::test]
#[should_panic(expected = "Verifications failed")]
async fn a_post_with_another_token_finds_no_answer() {
    let source = recorded("post_success").await;
    let registry = Registry::new();
    let other = BearerToken::new("another-robot-token".to_owned()).unwrap();

    let error = post(
        &source.url(),
        &other,
        &recorded_body(),
        ClientSettings::default(),
        &registry,
    )
    .await
    .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_REJECTED");
    drop(source);
}

#[tokio::test]
async fn a_post_to_an_insecure_origin_is_refused_before_any_attempt() {
    let registry = Registry::new();

    let error = post(
        "http://example.com/",
        &robot_token(),
        &recorded_body(),
        ClientSettings::default(),
        &registry,
    )
    .await
    .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_INSECURE_ORIGIN");
    assert!(attempts(&registry, "sample").is_empty());
}

#[tokio::test]
async fn a_body_that_cannot_be_written_as_json_is_refused_before_any_attempt() {
    let registry = Registry::new();
    let base = format!("http://127.0.0.1:{}/", closed_port());
    // JSON has no object whose keys are not strings, so serde_json refuses this map.
    let body = BTreeMap::from([((1_u8, 2_u8), 3_u8)]);

    let error = post(
        &base,
        &robot_token(),
        &body,
        ClientSettings::default(),
        &registry,
    )
    .await
    .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(
        std::error::Error::source(&error).unwrap().to_string(),
        "the request's body could not be written as JSON"
    );
    assert!(attempts(&registry, "sample").is_empty());
}
