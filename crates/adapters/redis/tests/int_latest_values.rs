//! The cache of latest quotes against a real Valkey, in a container of each test's own: a quote
//! kept with its time until its time to live ends, replaced with its time to live, many read in
//! one call in the order asked, and a value the adapter did not write.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::time::{Duration, Instant};

use barras_adapter_redis::{LatestValues, Tick, Valkey, ValkeyUrl};
use barras_testkit::ValkeyContainer;
use serde_json::json;
use time::OffsetDateTime;

fn latest_values(container: &ValkeyContainer) -> LatestValues {
    Valkey::new(&ValkeyUrl::parse(container.url()).unwrap())
        .unwrap()
        .latest_values()
}

fn tick(symbol: &str, price: &str) -> Tick {
    Tick {
        symbol: symbol.to_owned(),
        at: OffsetDateTime::from_unix_timestamp_nanos(1_795_887_455_087_000_000).unwrap(),
        data: json!({ "price": price }),
    }
}

/// The time to live of `key` in milliseconds, read over a connection of the test's own, which
/// answers within milliseconds.
async fn pttl(container: &ValkeyContainer, key: &str) -> i64 {
    let mut connection = redis::Client::open(container.url())
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    redis::cmd("PTTL")
        .arg(key)
        .query_async(&mut connection)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_quote_is_kept_with_its_time_until_its_time_to_live_ends() {
    let container = ValkeyContainer::start().await;
    let values = latest_values(&container);
    let quote = tick("BTC-COP", "412000000.50");
    let set_at = Instant::now();

    values
        .set_quote(&quote, Duration::from_secs(2))
        .await
        .unwrap();

    assert_eq!(values.quotes(&["BTC-COP"]).await.unwrap(), [Some(quote)]);
    let ttl = pttl(&container, "barras:rt:quote:BTC-COP").await;
    // Of the 2 seconds, no more is gone than the time since the quote was set, give or take the
    // two milliseconds that rounding can cost, however long a busy machine took.
    let gone = i64::try_from(set_at.elapsed().as_millis()).unwrap();
    assert!(
        ttl <= 2000 && ttl >= 2000 - gone - 2,
        "{ttl} ms left after {gone} ms"
    );
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert_eq!(values.quotes(&["BTC-COP"]).await.unwrap(), [None]);
}

#[tokio::test]
async fn many_quotes_are_read_in_one_call_in_the_order_asked() {
    let container = ValkeyContainer::start().await;
    let values = latest_values(&container);
    let bitcoin = tick("BTC-COP", "1");
    let ether = tick("ETH-COP", "2");
    for quote in [&bitcoin, &ether] {
        values
            .set_quote(quote, Duration::from_secs(60))
            .await
            .unwrap();
    }
    container.cli(&["CONFIG", "RESETSTAT"]);

    let quotes = values
        .quotes(&["ETH-COP", "USDT-COP", "BTC-COP"])
        .await
        .unwrap();

    assert_eq!(quotes, [Some(ether), None, Some(bitcoin)]);
    let stats = container.cli(&["INFO", "commandstats"]);
    assert!(stats.contains("cmdstat_mget:calls=1,"), "{stats}");
    assert!(!stats.contains("cmdstat_get:"), "{stats}");
}

#[tokio::test]
async fn no_symbol_asks_nothing() {
    let container = ValkeyContainer::start().await;
    let values = latest_values(&container);

    assert_eq!(values.quotes(&[]).await.unwrap(), []);
}

#[tokio::test]
async fn setting_again_replaces_the_quote_and_its_time_to_live() {
    let container = ValkeyContainer::start().await;
    let values = latest_values(&container);
    values
        .set_quote(&tick("BTC-COP", "1"), Duration::from_secs(5))
        .await
        .unwrap();

    values
        .set_quote(&tick("BTC-COP", "2"), Duration::from_secs(60))
        .await
        .unwrap();

    assert_eq!(
        values.quotes(&["BTC-COP"]).await.unwrap(),
        [Some(tick("BTC-COP", "2"))]
    );
    let ttl = pttl(&container, "barras:rt:quote:BTC-COP").await;
    assert!(ttl > 55_000 && ttl <= 60_000, "{ttl}");
}

#[tokio::test]
async fn a_value_the_adapter_did_not_write_is_no_quote() {
    let container = ValkeyContainer::start().await;
    let values = latest_values(&container);
    container.cli(&["SET", "barras:rt:quote:BTC-COP", "not json"]);
    container.cli(&["SET", "barras:rt:quote:ETH-COP", r#"{"price":"2"}"#]);
    values
        .set_quote(&tick("USDT-COP", "4000"), Duration::from_secs(60))
        .await
        .unwrap();

    let quotes = values
        .quotes(&["BTC-COP", "ETH-COP", "USDT-COP"])
        .await
        .unwrap();

    assert_eq!(quotes, [None, None, Some(tick("USDT-COP", "4000"))]);
}
