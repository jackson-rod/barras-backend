//! The contract tests of the banks' rates (BAR-39 plan, task 3): the provider against recorded
//! sources, each answering from a recording in `tests/fixtures/bank_rates/`. The rows were captured
//! by hand and trimmed; the other recordings were written by hand from them. A recorded source needs
//! no Docker, so these run in `just test`.

use barras_indicators::domain::bank_rate::{BankProduct, PublishedRate};
use barras_indicators::ports::BankRateSource as _;
use barras_kernel::{AppError as _, Institution};
use barras_testkit::RecordedSource;
use prometheus::Registry;
use rust_decimal::Decimal;
use time::Date;
use time::macros::date;

use super::attempts;
use crate::client::tests::answering_once;
use crate::{BankRatesProvider, ClientSettings, ProviderMetrics, SourceUrl, UserAgent};

/// The first day the recordings are asked for.
const FROM: Date = date!(2026 - 12 - 13);

/// The source answering the recording `name` of the banks' fixtures.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/bank_rates/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

/// The provider of the dataset at `url`, its metrics in `registry`.
fn provider_at(url: &str, registry: &Registry) -> BankRatesProvider {
    let metrics = ProviderMetrics::register(registry).unwrap();
    BankRatesProvider::new(
        &SourceUrl::parse(url).unwrap(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        ClientSettings::default(),
        &metrics,
    )
    .unwrap()
}

/// The provider of the dataset that `source` serves, at the path of the real one.
fn provider_of(source: &RecordedSource, registry: &Registry) -> BankRatesProvider {
    provider_at(
        &format!("{}/resource/axk9-g2nh.json", source.url()),
        registry,
    )
}

/// The rate of a bank's product in the cut of a day, of those read.
fn rate_of(
    rates: &[PublishedRate],
    institution: Institution,
    (code, min_days): (&str, u16),
    cut_date: Date,
) -> Decimal {
    let product = BankProduct::from_code(code, min_days).unwrap();
    let of = |rate: &&PublishedRate| {
        (rate.institution, rate.product, rate.cut_date) == (institution, product, cut_date)
    };
    rates.iter().find(of).unwrap().rate.unwrap()
}

#[tokio::test]
async fn asks_for_the_cuts_from_a_day_on_and_reads_each_banks_savings_and_terms() {
    // The recording answers the query exactly as it was sent to the source by hand, and nothing
    // else: the account 40 is not among those it names.
    let source = recorded("success").await;
    let registry = Registry::new();

    let rates = provider_of(&source, &registry).fetch(FROM).await.unwrap();

    assert_eq!(rates.len(), 42);
    let (friday, monday) = (date!(2026 - 12 - 18), date!(2026 - 12 - 21));
    for (institution, product, cut_date, rate) in [
        (Institution::Bancolombia, ("savings", 0), friday, "0.07"),
        (Institution::Bancolombia, ("cdt", 45), monday, "11.32"),
        (Institution::Bancolombia, ("cdt", 361), monday, "12.92"),
        (Institution::Bbva, ("cdt", 30), monday, "2.2"),
        (Institution::Nu, ("savings", 0), friday, "8.65"),
        (Institution::Nu, ("savings", 0), monday, "8.71"),
        (Institution::Nu, ("cdt", 90), monday, "9.9"),
        (Institution::Nequi, ("savings", 0), monday, "0.1"),
    ] {
        assert_eq!(
            rate_of(&rates, institution, product, cut_date).to_string(),
            rate,
            "{institution:?} {product:?}"
        );
    }
    assert_eq!(attempts(&registry, "bank_rates"), ["succeeded 1"]);
}

#[tokio::test]
async fn an_account_relabelled_refuses_the_document_and_is_not_asked_again() {
    let source = recorded("account_relabelled").await;
    let registry = Registry::new();

    let error = provider_of(&source, &registry).rates(FROM).await;

    let error = error.unwrap_err();
    assert_eq!(error.code(), "BANK_RATES_FAILED");
    let cause = std::error::Error::source(&error).unwrap();
    assert_eq!(
        cause.source().unwrap().to_string(),
        "the body is not the document expected: an account has another label"
    );
    assert_eq!(attempts(&registry, "bank_rates"), ["unexpected_response 1"]);
}

#[tokio::test]
async fn a_row_of_a_bank_or_an_account_barras_does_not_keep_is_passed_over() {
    let source = recorded("rows_not_asked_for").await;

    let rates = provider_of(&source, &Registry::new()).fetch(FROM).await;

    let rates = rates.unwrap();
    assert_eq!(rates.len(), 1);
    assert_eq!(rates[0].institution, Institution::Nequi);
    assert_eq!(rates[0].product, BankProduct::Savings);
}

#[tokio::test]
async fn days_without_a_cut_have_no_rates() {
    let source = recorded("no_data").await;

    let rates = provider_of(&source, &Registry::new()).fetch(FROM).await;

    assert_eq!(rates.unwrap(), []);
}

#[tokio::test]
async fn asks_again_after_an_outage() {
    let source = recorded("unavailable_then_success").await;
    let registry = Registry::new();

    let rates = provider_of(&source, &registry).rates(FROM).await;

    assert_eq!(rates.unwrap().len(), 42);
    assert_eq!(
        attempts(&registry, "bank_rates"),
        ["succeeded 1", "unavailable 1"]
    );
}

#[tokio::test]
async fn a_body_over_1_mib_is_refused_unread_and_not_asked_for_again() {
    let (url, server) = answering_once(b"HTTP/1.1 200 OK\r\ncontent-length: 1048577\r\n\r\n").await;
    let registry = Registry::new();

    let error = provider_at(url.as_str(), &registry).fetch(FROM).await;

    let error = error.unwrap_err();
    assert_eq!(error.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(
        std::error::Error::source(&error).unwrap().to_string(),
        "the body is longer than 1048576 bytes"
    );
    assert_eq!(attempts(&registry, "bank_rates"), ["unexpected_response 1"]);
    server.await.unwrap();
}

#[test]
fn it_shows_the_sources_host_alone_and_whom_the_rates_are_owed_to() {
    let provider = provider_at(
        "https://user:secret@www.datos.gov.co/resource/axk9-g2nh.json?$$app_token=secret",
        &Registry::new(),
    );

    assert_eq!(
        format!("{provider:?}"),
        r#"BankRatesProvider { host: "www.datos.gov.co", .. }"#
    );
    let attribution = provider.attribution();
    assert_eq!(
        attribution.source,
        "Superintendencia Financiera de Colombia"
    );
    assert!(attribution.text.contains("CC BY-SA 4.0"));
    assert_eq!(attribution.link, "https://www.datos.gov.co/d/axk9-g2nh");
}
