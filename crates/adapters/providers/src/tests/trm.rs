//! The TRM's contract tests (BAR-21 plan, task 5): the provider against recorded sources, each
//! answering from a recording in `tests/fixtures/datos_gov_co/`. The rows were captured by hand;
//! the other recordings were written by hand. A recorded source needs no Docker, so these run in
//! `just test`.

use barras_indicators::domain::trm::TrmPeriod;
use barras_testkit::RecordedSource;
use prometheus::Registry;
use rust_decimal::Decimal;
use time::macros::date;

use super::attempts;
use crate::{ClientSettings, ProviderMetrics, SourceUrl, TrmProvider, UserAgent};

/// The source answering the recording `name` of the TRM's fixtures.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/datos_gov_co/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

/// The provider of the TRM at `url`, its metrics in `registry`.
fn provider_at(url: &str, registry: &Registry) -> TrmProvider {
    let metrics = ProviderMetrics::register(registry).unwrap();
    TrmProvider::new(
        &SourceUrl::parse(url).unwrap(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        ClientSettings::default(),
        &metrics,
    )
    .unwrap()
}

/// The provider of the dataset that `source` serves, at the path of the real one.
fn provider_of(source: &RecordedSource, registry: &Registry) -> TrmProvider {
    provider_at(
        &format!("{}/resource/32sa-8pi3.json", source.url()),
        registry,
    )
}

fn decimal(text: &str) -> Decimal {
    Decimal::from_str_exact(text).unwrap()
}

#[tokio::test]
async fn asks_for_the_thirty_latest_rows_and_reads_a_weekdays_period_and_a_weekends_of_three_days()
{
    // The recording answers the query exactly as sent, `%24order=vigenciadesde+DESC&%24limit=30`,
    // and nothing else.
    let source = recorded("success").await;
    let registry = Registry::new();

    let periods = provider_of(&source, &registry).fetch().await.unwrap();

    assert_eq!(periods.len(), 30);
    assert_eq!(
        periods[0],
        TrmPeriod {
            first_day: date!(2026 - 12 - 18),
            last_day: date!(2026 - 12 - 18),
            value: decimal("3459.43"),
        }
    );
    assert_eq!(
        periods[1],
        TrmPeriod {
            first_day: date!(2026 - 12 - 17),
            last_day: date!(2026 - 12 - 17),
            value: decimal("3476.11"),
        }
    );
    assert!(periods.contains(&TrmPeriod {
        first_day: date!(2026 - 12 - 12),
        last_day: date!(2026 - 12 - 14),
        value: decimal("3507.07"),
    }));
    assert_eq!(
        periods[29],
        TrmPeriod {
            first_day: date!(2026 - 10 - 31),
            last_day: date!(2026 - 11 - 03),
            value: decimal("3182.99"),
        }
    );
    assert_eq!(attempts(&registry, "datos_gov_co"), ["succeeded 1"]);
}

#[tokio::test]
async fn sends_its_own_query_in_place_of_one_the_url_carries() {
    // The recording answers `%24order=vigenciadesde+DESC&%24limit=30` alone, and fails the test on
    // any other request.
    let source = recorded("success").await;
    let registry = Registry::new();
    let provider = provider_at(
        &format!("{}/resource/32sa-8pi3.json?%24limit=5", source.url()),
        &registry,
    );

    let periods = provider.fetch().await.unwrap();

    assert_eq!(periods.len(), 30);
}

#[tokio::test]
async fn tries_a_5xx_again_and_reads_the_rows_that_follow() {
    let source = recorded("unavailable_then_success").await;
    let registry = Registry::new();

    let periods = provider_of(&source, &registry).fetch().await.unwrap();

    assert_eq!(periods.len(), 30);
    assert_eq!(
        attempts(&registry, "datos_gov_co"),
        ["succeeded 1", "unavailable 1"]
    );
}

#[tokio::test]
async fn refuses_a_row_of_another_unit_a_day_not_at_midnight_and_a_value_not_a_decimal() {
    // In order: `unidad` USD; `vigenciadesde` at noon; `vigenciahasta` at noon; `valor` "3476,11".
    let source = recorded("not_the_document").await;
    let registry = Registry::new();
    let provider = provider_of(&source, &registry);

    for _ in 0..4 {
        let error = provider.fetch().await.unwrap_err();
        assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    }
    assert_eq!(
        attempts(&registry, "datos_gov_co"),
        ["unexpected_response 4"]
    );
}

#[tokio::test]
async fn refuses_more_rows_than_it_asks_for_and_does_not_ask_again() {
    // The 30 rows of `success` and one more, each a period it reads, as a source that ignores
    // `$limit` would send them.
    let source = recorded("one_row_too_many").await;
    let registry = Registry::new();

    let error = provider_of(&source, &registry).fetch().await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(
        attempts(&registry, "datos_gov_co"),
        ["unexpected_response 1"]
    );
}

#[test]
fn its_debug_names_the_sources_host_alone() {
    let registry = Registry::new();
    let provider = provider_at(
        "https://user:secret@www.datos.gov.co/resource/32sa-8pi3.json?$$app_token=secret",
        &registry,
    );

    let shown = format!("{provider:?}");

    assert_eq!(shown, r#"TrmProvider { host: "www.datos.gov.co", .. }"#);
}

#[test]
fn its_attribution_names_the_superintendencia_and_the_datasets_licence() {
    let registry = Registry::new();
    let provider = provider_at(
        "https://www.datos.gov.co/resource/32sa-8pi3.json",
        &registry,
    );

    let attribution = provider.attribution();

    assert_eq!(
        attribution.source,
        "Superintendencia Financiera de Colombia"
    );
    assert!(attribution.text.contains("CC BY-SA 4.0"));
    assert_eq!(attribution.link, "https://www.datos.gov.co/d/32sa-8pi3");
}
