//! The sample provider's contract tests (BAR-6 spec §7): the provider against recorded sources,
//! each answering from a recording in `tests/fixtures/sample/`, which fails the test on a request
//! it holds no exchange for and on an exchange no request asked for. A recorded source needs no
//! Docker, so these run in `just test`.

use std::time::{Duration, Instant};

use barras_testkit::{RecordedSource, closed_port};
use prometheus::Registry;
use url::Url;

use super::attempts;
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

#[tokio::test]
async fn the_recorded_document_is_read() {
    let source = recorded("success").await;
    let registry = Registry::new();

    let document = sample_at(&source.url(), ClientSettings::default(), &registry)
        .fetch()
        .await
        .unwrap();

    assert_eq!(document, recorded_document());
    assert_eq!(attempts(&registry, "sample"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_body_as_long_as_the_limit_is_read_and_one_byte_more_is_refused() {
    let length = include_bytes!("../../tests/fixtures/sample/items.json").len();
    let mut read = Vec::new();
    for max_body_bytes in [length, length - 1] {
        let source = recorded("success").await;
        let settings = ClientSettings {
            max_body_bytes,
            ..ClientSettings::default()
        };
        let answer = sample_at(&source.url(), settings, &Registry::new())
            .fetch()
            .await;
        read.push(answer.map_err(|error| error.code()));
    }

    assert_eq!(
        read,
        [Ok(recorded_document()), Err("PROVIDER_UNEXPECTED_RESPONSE")]
    );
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
    assert_eq!(
        attempts(&registry, "sample"),
        ["succeeded 1", "unavailable 1"]
    );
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
    assert_eq!(
        attempts(&registry, "sample"),
        ["rate_limited 1", "succeeded 1"]
    );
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
    assert_eq!(attempts(&registry, "sample"), ["rate_limited 1"]);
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
    assert_eq!(attempts(&registry, "sample"), ["timeout 3"]);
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
    assert_eq!(attempts(&registry, "sample"), ["unexpected_response 1"]);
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
    assert_eq!(attempts(&registry, "sample"), ["rejected 1"]);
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
    assert_eq!(attempts(&registry, "sample"), ["unavailable 3"]);
}
