//! The contract tests of Bitstamp's REST API (BAR-34 plan S11): the provider against recorded
//! sources, each answering from a recording in `tests/fixtures/bitstamp_rest/`, captured from the
//! source but for those that say they were written by hand. They need no Docker, so they run in
//! `just test`.

use std::time::Duration;

use barras_testkit::RecordedSource;
use prometheus::Registry;
use time::OffsetDateTime;
use time::macros::datetime;
use tokio::time::Instant;

use super::attempts;
use crate::{
    BitstampBar, BitstampBars, BitstampRest, BitstampStep, BitstampTicker, ClientSettings,
    ProviderMetrics, SourceUrl, UserAgent,
};

/// The last of the minutes recorded.
const LAST_MINUTE: OffsetDateTime = datetime!(2026-12-22 04:35 UTC);

/// The source answering the recording `name` of Bitstamp's fixtures.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/bitstamp_rest/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

/// The provider of the API at `url`, its metrics in `registry`.
fn provider_at(url: &str, registry: &Registry) -> BitstampRest {
    let metrics = ProviderMetrics::register(registry).unwrap();
    BitstampRest::new(
        &SourceUrl::parse(url).unwrap(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        ClientSettings::default(),
        &metrics,
    )
    .unwrap()
}

fn bar(starts_at: OffsetDateTime, [open, high, low, close, volume]: [&str; 5]) -> BitstampBar {
    BitstampBar {
        starts_at,
        open: open.to_owned(),
        high: high.to_owned(),
        low: low.to_owned(),
        close: close.to_owned(),
        volume: volume.to_owned(),
    }
}

/// The answer of a page whose every bar was read.
fn found(bars: Vec<BitstampBar>) -> BitstampBars {
    let refused = Vec::new();
    BitstampBars::Found { bars, refused }
}

#[tokio::test]
async fn reads_a_line_for_each_pair_its_numbers_as_written() {
    let source = recorded("read_ticker").await;
    let registry = Registry::new();

    let ticker = provider_at(&source.url(), &registry)
        .ticker()
        .await
        .unwrap();

    assert!(ticker.refused.is_empty());
    let ticker = ticker.lines;
    let pairs: Vec<&str> = ticker.iter().map(|line| line.pair.as_str()).collect();
    assert_eq!(
        pairs,
        ["btcusd", "eth2eth", "shibusd", "dogeusd", "btcusd-perp"]
    );
    assert_eq!(
        ticker[0],
        BitstampTicker {
            pair: "btcusd".to_owned(),
            last: "45742.91".to_owned(),
            open_24h: "45549.40".to_owned(),
            high_24h: "46044.84".to_owned(),
            low_24h: "44425.90".to_owned(),
            volume_24h: "1759.74379996".to_owned(),
            vwap_24h: "45133.05".to_owned(),
            at: datetime!(2026-12-22 03:50:44 UTC),
        }
    );
    // A pair that traded nothing in 24 hours: whether its zeros make a quote is the module's rule.
    assert_eq!(ticker[1].last, "0.95099059");
    assert_eq!(ticker[1].open_24h, "0.00000000");
    assert_eq!(attempts(&registry, "bitstamp_rest"), ["succeeded 1"]);
}

#[tokio::test]
async fn reads_the_closed_minutes_up_to_the_one_asked_for() {
    let source = recorded("read_minutes").await;

    let bars = provider_at(&source.url(), &Registry::new())
        .bars("btcusd", BitstampStep::Minute, LAST_MINUTE, 3)
        .await
        .unwrap();

    assert_eq!(
        bars,
        found(vec![
            bar(
                datetime!(2026-12-22 04:33 UTC),
                ["45703.32", "45703.32", "45680.58", "45682.77", "0.38729419"]
            ),
            bar(
                datetime!(2026-12-22 04:34 UTC),
                ["45680.58", "45680.58", "45658.44", "45669.46", "0.17070136"]
            ),
            bar(
                LAST_MINUTE,
                ["45694.65", "45694.65", "45688.29", "45688.29", "0.20269629"]
            ),
        ])
    );
}

#[tokio::test]
async fn reads_the_hours_the_one_still_open_included() {
    let source = recorded("read_hours").await;
    let open_hour = datetime!(2026-12-22 04:00 UTC);

    let bars = provider_at(&source.url(), &Registry::new())
        .bars("btcusd", BitstampStep::Hour, open_hour, 3)
        .await
        .unwrap();

    let BitstampBars::Found { bars, .. } = bars else {
        panic!("the pair was unknown");
    };
    let starts: Vec<OffsetDateTime> = bars.iter().map(|bar| bar.starts_at).collect();
    assert_eq!(
        starts,
        [
            datetime!(2026-12-22 02:00 UTC),
            datetime!(2026-12-22 03:00 UTC),
            open_hour
        ]
    );
}

#[tokio::test]
async fn the_first_hours_of_a_pair_are_read_with_those_that_had_no_trade() {
    let source = recorded("read_first_hours").await;
    let last = datetime!(2011-08-18 15:00 UTC);

    let bars = provider_at(&source.url(), &Registry::new())
        .bars("btcusd", BitstampStep::Hour, last, 5)
        .await
        .unwrap();

    let hour = |back: i64, volume| {
        let price = "10.90";
        bar(
            last - time::Duration::hours(back),
            [price, price, price, price, volume],
        )
    };
    let none = "0.00000000";
    let expected = vec![
        hour(3, "0.48990826"),
        hour(2, none),
        hour(1, none),
        hour(0, none),
    ];
    assert_eq!(bars, found(expected));
}

#[tokio::test]
async fn a_page_before_the_pair_s_listing_has_no_bars() {
    let source = recorded("read_before_listing").await;

    let bars = provider_at(&source.url(), &Registry::new())
        .bars(
            "btcusd",
            BitstampStep::Hour,
            datetime!(2001-09-09 01:46:40 UTC),
            960,
        )
        .await
        .unwrap();

    assert_eq!(bars, found(Vec::new()));
}

#[tokio::test]
async fn a_pair_the_source_does_not_know_is_an_answer() {
    let source = recorded("read_unknown_pair").await;
    let registry = Registry::new();

    let bars = provider_at(&source.url(), &registry)
        .bars("nosuchpair", BitstampStep::Minute, LAST_MINUTE, 3)
        .await
        .unwrap();

    assert_eq!(bars, BitstampBars::PairUnknown);
    assert_eq!(attempts(&registry, "bitstamp_rest"), ["rejected 1"]);
}

#[tokio::test]
async fn a_pair_of_another_form_is_unknown_and_never_asked_for() {
    let registry = Registry::new();
    // Nothing listens there: a request would fail.
    let provider = provider_at("http://127.0.0.1:9", &registry);

    for pair in ["BTCUSD", "btc/usd", "../ticker", ""] {
        let bars = provider
            .bars(pair, BitstampStep::Minute, LAST_MINUTE, 3)
            .await
            .unwrap();
        assert_eq!(bars, BitstampBars::PairUnknown, "{pair}");
    }

    assert!(attempts(&registry, "bitstamp_rest").is_empty());
}

#[tokio::test]
async fn a_request_made_again_waits_for_its_turn_too() {
    // A 503, then the ticker: the jitter before the second attempt may be nothing, the pace never.
    let source = recorded("unavailable_then_ticker").await;
    let registry = Registry::new();
    let provider = provider_at(&source.url(), &registry);
    let start = Instant::now();

    provider.ticker().await.unwrap();

    assert!(start.elapsed() >= Duration::from_millis(250));
    assert_eq!(
        attempts(&registry, "bitstamp_rest"),
        ["succeeded 1", "unavailable 1"]
    );
}

#[tokio::test]
async fn another_document_is_not_what_the_adapter_reads() {
    let source = recorded("not_the_document").await;
    let provider = provider_at(&source.url(), &Registry::new());

    let ticker = provider.ticker().await.unwrap_err();
    let bars = provider
        .bars("btcusd", BitstampStep::Minute, LAST_MINUTE, 3)
        .await
        .unwrap_err();

    assert_eq!(ticker.code(), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(bars.code(), "PROVIDER_UNEXPECTED_RESPONSE");
}

#[tokio::test]
async fn an_element_it_cannot_read_is_refused_alone_and_a_page_with_an_undated_bar_whole() {
    let source = recorded("unreadable_elements").await;
    let provider = provider_at(&source.url(), &Registry::new());
    let minutes = || provider.bars("btcusd", BitstampStep::Minute, LAST_MINUTE, 3);

    let ticker = provider.ticker().await.unwrap();
    let bars = minutes().await.unwrap();
    let undated = minutes().await.unwrap_err();

    let read: Vec<&str> = ticker.lines.iter().map(|line| line.pair.as_str()).collect();
    assert_eq!(read, ["btcusd", "xrpusd"]);
    // Two lines more name no pair.
    assert_eq!(ticker.refused, ["ethusd", "solusd", "adausd"]);
    let BitstampBars::Found { bars, refused } = bars else {
        panic!("the pair was unknown");
    };
    let starts: Vec<OffsetDateTime> = bars.iter().map(|bar| bar.starts_at).collect();
    assert_eq!(starts, [datetime!(2026-12-22 04:33 UTC), LAST_MINUTE]);
    assert_eq!(refused, [datetime!(2026-12-22 04:34 UTC)]);
    assert_eq!(undated.code(), "PROVIDER_UNEXPECTED_RESPONSE");
}

#[test]
fn it_names_its_source_and_its_debug_shows_the_host_alone() {
    let provider = provider_at(
        "https://user:s3cr3t@www.bitstamp.net/?key=s3cr3t",
        &Registry::new(),
    );

    assert_eq!(provider.attribution().source, "Bitstamp");
    assert_eq!(provider.attribution().link, "https://www.bitstamp.net");
    assert_eq!(
        format!("{provider:?}"),
        r#"BitstampRest { host: "www.bitstamp.net", .. }"#
    );
}
