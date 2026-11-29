//! The cache of latest values against a real Valkey, in a container of each test's own: a value
//! read back until its time to live ends, replaced with its time to live, and a value the adapter
//! did not write.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::time::Duration;

use barras_adapter_redis::{LatestValues, Valkey, ValkeyError, ValkeyUrl, ValueKey};
use barras_testkit::ValkeyContainer;
use serde_json::json;

fn latest_values(container: &ValkeyContainer) -> LatestValues {
    Valkey::new(&ValkeyUrl::parse(container.url()).unwrap())
        .unwrap()
        .latest_values()
}

#[tokio::test]
async fn a_value_is_read_back_until_its_time_to_live_ends() {
    let container = ValkeyContainer::start().await;
    let values = latest_values(&container);
    let key = ValueKey::quote("BTC-COP");
    let quote = json!({ "price": "412000000.50", "change": "-0.8" });

    values
        .set(&key, &quote, Duration::from_millis(400))
        .await
        .unwrap();

    assert_eq!(values.get(&key).await.unwrap(), Some(quote));
    let ttl: i64 = container
        .cli(&["PTTL", "barras:rt:quote:BTC-COP"])
        .parse()
        .unwrap();
    assert!(ttl > 0 && ttl <= 400, "{ttl}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(values.get(&key).await.unwrap(), None);
}

#[tokio::test]
async fn a_key_never_written_has_no_value() {
    let container = ValkeyContainer::start().await;
    let values = latest_values(&container);

    assert_eq!(values.get(&ValueKey::quote("ETH-COP")).await.unwrap(), None);
}

#[tokio::test]
async fn setting_again_replaces_the_value_and_its_time_to_live() {
    let container = ValkeyContainer::start().await;
    let values = latest_values(&container);
    let key = ValueKey::quote("BTC-COP");
    values
        .set(&key, &json!({ "price": "1" }), Duration::from_secs(5))
        .await
        .unwrap();

    values
        .set(&key, &json!({ "price": "2" }), Duration::from_secs(60))
        .await
        .unwrap();

    assert_eq!(
        values.get(&key).await.unwrap(),
        Some(json!({ "price": "2" }))
    );
    let ttl: i64 = container.cli(&["PTTL", key.as_str()]).parse().unwrap();
    assert!(ttl > 55_000 && ttl <= 60_000, "{ttl}");
}

#[tokio::test]
async fn a_value_the_adapter_did_not_write_is_unreadable() {
    let container = ValkeyContainer::start().await;
    let values = latest_values(&container);
    let key = ValueKey::quote("BTC-COP");
    container.cli(&["SET", key.as_str(), "not json"]);

    let error = values.get(&key).await.unwrap_err();

    assert!(matches!(error, ValkeyError::Unreadable(_)), "{error:?}");
}
