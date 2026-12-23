//! The contract tests of the official figures (BAR-39 plan, task 3): the provider against recorded
//! sources, each answering from a recording in `tests/fixtures/oecd/`. The two documents were
//! captured by hand and trimmed. A recorded source needs no Docker, so these run in `just test`.

use std::collections::BTreeMap;

use barras_indicators::domain::period::Period;
use barras_indicators::domain::series::Series;
use barras_indicators::ports::SeriesSource as _;
use barras_kernel::AppError as _;
use barras_testkit::RecordedSource;
use prometheus::Registry;

use super::attempts;
use crate::client::tests::answering_once;
use crate::{ClientSettings, OecdProvider, ProviderMetrics, SourceUrl, UserAgent};

/// The source answering the recording `name` of the figures' fixtures.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/oecd/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

/// The provider of the service at `url`, its metrics in `registry`.
fn provider_at(url: &str, registry: &Registry) -> OecdProvider {
    let metrics = ProviderMetrics::register(registry).unwrap();
    OecdProvider::new(
        &SourceUrl::parse(url).unwrap(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        ClientSettings::default(),
        &metrics,
    )
    .unwrap()
}

/// The provider of the recorded service, at the path of its API.
fn provider_of(source: &RecordedSource, registry: &Registry) -> OecdProvider {
    provider_at(&format!("{}/public/rest/data", source.url()), registry)
}

fn month(text: &str) -> Period {
    Period::parse(text).unwrap()
}

#[tokio::test]
async fn asks_for_each_series_from_a_month_on_and_reads_its_months_exactly() {
    // The recording answers each path and query exactly as sent, with the `accept` it names, and
    // nothing else.
    let source = recorded("success").await;
    let registry = Registry::new();
    let provider = provider_of(&source, &registry);

    for (series, expected) in [
        (
            Series::Inflation,
            [
                ("2018-02", "3.372025"),
                ("2026-08", "6.241686"),
                ("2026-09", "6.289791"),
                ("2026-10", "6.302132"),
                ("2026-11", "6.6171"),
            ],
        ),
        (
            Series::Unemployment,
            [
                ("2010-01", "14.88"),
                ("2026-07", "8.1"),
                ("2026-08", "9.36"),
                ("2026-09", "8.02"),
                ("2026-10", "8.39"),
            ],
        ),
    ] {
        let months = provider.fetch(series, Period::EARLIEST).await.unwrap();
        assert_eq!(months.len(), 5);
        let read: BTreeMap<_, _> = months
            .into_iter()
            .map(|month| (month.period, month.value.unwrap().to_string()))
            .collect();
        let expected = expected.map(|(period, value)| (period.to_owned(), value.to_owned()));
        assert_eq!(read, BTreeMap::from(expected), "{series:?}");
    }
    assert_eq!(attempts(&registry, "oecd"), ["succeeded 2"]);
}

#[tokio::test]
async fn appends_to_the_path_of_its_base_with_or_without_a_final_slash() {
    let source = recorded("another_base").await;

    for base in ["/mirror/data", "/mirror/data/"] {
        let provider = provider_at(&format!("{}{base}", source.url()), &Registry::new());
        let months = provider.fetch(Series::Inflation, Period::EARLIEST).await;
        assert_eq!(months.unwrap().len(), 5, "{base}");
    }
}

#[tokio::test]
async fn refuses_another_series_and_does_not_ask_again() {
    let source = recorded("another_series").await;
    let registry = Registry::new();
    let provider = provider_of(&source, &registry);

    let error = provider.fetch(Series::Inflation, month("2024-12")).await;

    assert_eq!(error.unwrap_err().code(), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(attempts(&registry, "oecd"), ["unexpected_response 1"]);
}

#[tokio::test]
async fn a_period_without_data_fails_the_series() {
    let source = recorded("no_data").await;
    let registry = Registry::new();
    let provider = provider_of(&source, &registry);

    let error = provider.months(Series::Inflation, month("2027-06")).await;

    let error = error.unwrap_err();
    assert_eq!(error.code(), "INDICATORS_FAILED");
    let cause = std::error::Error::source(&error).unwrap().to_string();
    assert_eq!(
        cause,
        "the provider refused the request with the status 404"
    );
    assert_eq!(attempts(&registry, "oecd"), ["rejected 1"]);
}

#[tokio::test]
async fn asks_again_after_an_outage() {
    let source = recorded("unavailable_then_success").await;
    let registry = Registry::new();
    let provider = provider_of(&source, &registry);

    let months = provider.months(Series::Inflation, Period::EARLIEST).await;

    assert_eq!(months.unwrap().len(), 5);
    assert_eq!(
        attempts(&registry, "oecd"),
        ["succeeded 1", "unavailable 1"]
    );
}

#[tokio::test]
async fn a_body_over_1_mib_is_refused_unread_and_not_asked_for_again() {
    let (url, server) = answering_once(b"HTTP/1.1 200 OK\r\ncontent-length: 1048577\r\n\r\n").await;
    let registry = Registry::new();

    let error = provider_at(url.as_str(), &registry)
        .fetch(Series::Inflation, Period::EARLIEST)
        .await;

    let error = error.unwrap_err();
    assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(
        std::error::Error::source(&error).unwrap().to_string(),
        "the body is longer than 1048576 bytes"
    );
    assert_eq!(attempts(&registry, "oecd"), ["unexpected_response 1"]);
    server.await.unwrap();
}

#[test]
fn it_shows_the_sources_host_alone_and_whom_the_figures_are_owed_to() {
    let provider = provider_at(
        "https://user:secret@sdmx.oecd.org/?key=secret",
        &Registry::new(),
    );

    assert_eq!(
        format!("{provider:?}"),
        r#"OecdProvider { host: "sdmx.oecd.org", .. }"#
    );
    let attribution = provider.attribution();
    assert_eq!(attribution.source, "DANE");
    assert_eq!(attribution.text, "Fuente: DANE, vía OCDE");
    assert_eq!(attribution.link, "https://data-explorer.oecd.org/");
}
