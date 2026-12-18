//! The dollar's pairs' contract tests (BAR-21 plan, task 5): the provider against recorded
//! sources, each answering from a recording in `tests/fixtures/open_er_api/`. The latest rates
//! were captured by hand; the other recordings were written by hand. A recorded source needs no
//! Docker, so these run in `just test`.

use barras_indicators::domain::cross::UnitsPerDollar;
use barras_kernel::Currency;
use barras_testkit::RecordedSource;
use prometheus::Registry;
use rust_decimal::Decimal;
use time::macros::datetime;

use super::attempts;
use crate::{ClientSettings, ProviderMetrics, SourceUrl, UsdPairsProvider, UserAgent};

/// The source answering the recording `name` of the pairs' fixtures.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/open_er_api/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

/// The provider of the pairs at `url`, its metrics in `registry`.
fn provider_at(url: &str, registry: &Registry) -> UsdPairsProvider {
    let metrics = ProviderMetrics::register(registry).unwrap();
    UsdPairsProvider::new(
        &SourceUrl::parse(url).unwrap(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        ClientSettings::default(),
        &metrics,
    )
    .unwrap()
}

/// The provider of the document that `source` serves, at the path of the real one.
fn provider_of(source: &RecordedSource, registry: &Registry) -> UsdPairsProvider {
    provider_at(&format!("{}/v6/latest/USD", source.url()), registry)
}

fn pair(currency: Currency, units: &str) -> UnitsPerDollar {
    UnitsPerDollar {
        currency,
        units: Decimal::from_str_exact(units).unwrap(),
    }
}

/// A currency the captured document does not carry.
fn bolivar_fuerte() -> Currency {
    Currency::new("VEF").unwrap()
}

#[tokio::test]
async fn reads_each_rate_asked_for_exactly_in_the_order_asked_with_the_documents_time() {
    let source = recorded("success").await;
    let registry = Registry::new();

    let rates = provider_of(&source, &registry)
        .fetch(&[Currency::VES, Currency::EUR])
        .await
        .unwrap();

    assert_eq!(rates.updated_at, datetime!(2026-12-18 00:02:31 UTC));
    assert_eq!(
        rates.pairs,
        [
            pair(Currency::VES, "940.7704"),
            pair(Currency::EUR, "0.93337")
        ]
    );
    assert_eq!(attempts(&registry, "open_er_api"), ["succeeded 1"]);
}

#[tokio::test]
async fn answers_a_currency_the_document_lacks_as_absent() {
    let source = recorded("success").await;
    let registry = Registry::new();

    let rates = provider_of(&source, &registry)
        .fetch(&[Currency::EUR, bolivar_fuerte(), Currency::COP])
        .await
        .unwrap();

    assert_eq!(
        rates.pairs,
        [
            pair(Currency::EUR, "0.93337"),
            pair(Currency::COP, "3457.213285"),
        ]
    );
}

#[tokio::test]
async fn reads_a_rate_written_with_an_exponent_exactly() {
    // The peso's is `3.457213285e3`, the euro's `9.3337E-1`.
    let source = recorded("exponents").await;
    let registry = Registry::new();

    let rates = provider_of(&source, &registry)
        .fetch(&[Currency::COP, Currency::EUR])
        .await
        .unwrap();

    assert_eq!(
        rates.pairs,
        [
            pair(Currency::COP, "3457.213285"),
            pair(Currency::EUR, "0.93337"),
        ]
    );
}

#[tokio::test]
async fn tries_a_5xx_again_and_reads_the_document_that_follows() {
    let source = recorded("unavailable_then_success").await;
    let registry = Registry::new();

    let rates = provider_of(&source, &registry)
        .fetch(&[Currency::EUR])
        .await
        .unwrap();

    assert_eq!(rates.pairs, [pair(Currency::EUR, "0.93337")]);
    assert_eq!(
        attempts(&registry, "open_er_api"),
        ["succeeded 1", "unavailable 1"]
    );
}

#[tokio::test]
async fn refuses_a_failed_result_another_base_a_time_not_whole_and_a_rate_asked_for_not_a_number() {
    // In order: `result` "error"; `base_code` "EUR"; the time `1797552151.5`; the euro's rate
    // the string "0.93337".
    let source = recorded("not_the_document").await;
    let registry = Registry::new();
    let provider = provider_of(&source, &registry);

    for _ in 0..4 {
        let error = provider.fetch(&[Currency::EUR]).await.unwrap_err();
        assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    }
    assert_eq!(
        attempts(&registry, "open_er_api"),
        ["unexpected_response 4"]
    );
}

#[tokio::test]
async fn reads_the_rates_asked_for_alone() {
    // The euro's rate is the string "0.93337", which only the euro's reading would refuse.
    let source = recorded("a_string_rate_not_asked").await;
    let registry = Registry::new();

    let rates = provider_of(&source, &registry)
        .fetch(&[Currency::VES])
        .await
        .unwrap();

    assert_eq!(rates.pairs, [pair(Currency::VES, "940.7704")]);
}

#[test]
fn its_debug_names_the_sources_host_alone() {
    let registry = Registry::new();
    let provider = provider_at(
        "https://user:secret@open.er-api.com/v6/latest/USD?key=secret",
        &registry,
    );

    let shown = format!("{provider:?}");

    assert_eq!(shown, r#"UsdPairsProvider { host: "open.er-api.com", .. }"#);
}

#[test]
fn its_attribution_is_the_one_exchange_rate_api_asks_for() {
    let registry = Registry::new();
    let provider = provider_at("https://open.er-api.com/v6/latest/USD", &registry);

    let attribution = provider.attribution();

    assert_eq!(attribution.source, "ExchangeRate-API");
    assert_eq!(attribution.text, "Rates By Exchange Rate API");
    assert_eq!(attribution.link, "https://www.exchangerate-api.com");
}
