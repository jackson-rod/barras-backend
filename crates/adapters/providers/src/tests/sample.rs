//! The sample provider's contract tests (BAR-6 spec §7): the provider against recorded sources,
//! each answering from a recording in `tests/fixtures/sample/`, which fails the test on a request
//! it holds no exchange for and on an exchange no request asked for. A recorded source needs no
//! Docker, so these run in `just test`.

use std::time::{Duration, Instant};

use barras_testkit::{RecordedSource, closed_port};
use prometheus::{Encoder as _, Registry, TextEncoder};
use url::Url;

use crate::sample::{SampleDocument, SampleItem, SampleProvider};
use crate::{ClientSettings, ProviderError, ProviderMetrics, UserAgent};

/// The source answering the recording `name` of the sample's fixtures.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/sample/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

/// The sample provider of the source at `base`, with `settings`, its metrics in `registry`.
fn sample_at(base: &str, settings: ClientSettings, registry: &Registry) -> SampleProvider {
    let metrics = ProviderMetrics::register(registry).unwrap();
    let user_agent = UserAgent::new("barras-test", "1.2.3").unwrap();
    SampleProvider::new(&Url::parse(base).unwrap(), &user_agent, settings, &metrics).unwrap()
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

/// Each outcome under which the sample's attempts were counted, with its count, as
/// `<outcome> <count>`.
fn attempts(registry: &Registry) -> Vec<String> {
    let mut text = Vec::new();
    TextEncoder::new()
        .encode(&registry.gather(), &mut text)
        .unwrap();
    let mut counted: Vec<String> = String::from_utf8(text)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("provider_requests_total{outcome=\""))
        .filter_map(|line| line.split_once("\",provider=\"sample\"} "))
        .filter(|(_, count)| *count != "0")
        .map(|(outcome, count)| format!("{outcome} {count}"))
        .collect();
    counted.sort();
    counted
}

#[tokio::test]
async fn the_recorded_document_is_read() {
    let source = recorded("success").await;
    let registry = Registry::new();

    let document = sample_at(&source.url(), ClientSettings::default(), &registry)
        .fetch()
        .await
        .unwrap();

    assert_eq!(document, recorded_document());
    assert_eq!(attempts(&registry), ["succeeded 1"]);
}

#[tokio::test]
async fn a_5xx_is_asked_again_and_the_success_after_it_read() {
    let source = recorded("unavailable_then_success").await;
    let registry = Registry::new();

    let document = sample_at(&source.url(), ClientSettings::default(), &registry)
        .fetch()
        .await
        .unwrap();

    assert_eq!(document, recorded_document());
    assert_eq!(attempts(&registry), ["succeeded 1", "unavailable 1"]);
}

#[tokio::test]
async fn a_429_is_asked_again_once_its_retry_after_has_passed() {
    let source = recorded("rate_limited_then_success").await;
    let registry = Registry::new();
    let sample = sample_at(&source.url(), ClientSettings::default(), &registry);

    let started = Instant::now();
    let document = sample.fetch().await.unwrap();

    assert!(started.elapsed() >= Duration::from_secs(1));
    assert_eq!(document, recorded_document());
    assert_eq!(attempts(&registry), ["rate_limited 1", "succeeded 1"]);
}

#[tokio::test]
async fn a_429_asking_more_than_30_seconds_answers_rate_limited_with_its_wait_at_once() {
    let source = recorded("rate_limited_for_long").await;
    let registry = Registry::new();

    let error = sample_at(&source.url(), ClientSettings::default(), &registry)
        .fetch()
        .await
        .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_RATE_LIMITED");
    assert!(matches!(
        error,
        ProviderError::RateLimited { retry_after: Some(wait) } if wait == Duration::from_secs(120)
    ));
    assert_eq!(attempts(&registry), ["rate_limited 1"]);
}

#[tokio::test]
async fn a_source_slower_than_the_request_timeout_gives_a_timeout_after_three_attempts() {
    let source = recorded("slow").await;
    let registry = Registry::new();
    let settings = ClientSettings {
        request_timeout: Duration::from_millis(200),
        ..ClientSettings::default()
    };

    let error = sample_at(&source.url(), settings, &registry)
        .fetch()
        .await
        .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_TIMEOUT");
    assert_eq!(attempts(&registry), ["timeout 3"]);
}

#[tokio::test]
async fn a_body_that_is_not_the_document_gives_an_unexpected_response_at_once() {
    let source = recorded("unexpected_body").await;
    let registry = Registry::new();

    let error = sample_at(&source.url(), ClientSettings::default(), &registry)
        .fetch()
        .await
        .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(attempts(&registry), ["unexpected_response 1"]);
}

#[tokio::test]
async fn a_4xx_gives_a_rejection_with_its_status_at_once() {
    let source = recorded("rejected").await;
    let registry = Registry::new();

    let error = sample_at(&source.url(), ClientSettings::default(), &registry)
        .fetch()
        .await
        .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_REJECTED");
    assert!(matches!(error, ProviderError::Rejected { status: 404 }));
    assert_eq!(attempts(&registry), ["rejected 1"]);
}

#[tokio::test]
async fn a_source_that_refuses_the_connection_is_unavailable_after_three_attempts() {
    let registry = Registry::new();
    let base = format!("http://127.0.0.1:{}/", closed_port());

    let error = sample_at(&base, ClientSettings::default(), &registry)
        .fetch()
        .await
        .unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    assert_eq!(attempts(&registry), ["unavailable 3"]);
}
