//! The bridge that publishes the quotes, against a Valkey container of each test's own (BAR-34 plan
//! S14): the tick, then the latest quote, kept for 7 days.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::time::Duration;

use barras_adapter_redis::{FanoutEvent, Tick, Valkey, ValkeyUrl};
use barras_ingest::quote_publisher::ValkeyQuotePublisher;
use barras_kernel::AppError;
use barras_markets::domain::instrument::SourcedInstrument;
use barras_markets::domain::instrument_class::InstrumentClass;
use barras_markets::ports::QuotePublisher;
use barras_markets::testing::{sample, sample_quote, sourced};
use barras_testkit::{ValkeyContainer, closed_port};
use time::OffsetDateTime;
use time::macros::datetime;

const AT: OffsetDateTime = datetime!(2026-12-21 15:00:01.25 UTC);

fn valkey(url: &str) -> Valkey {
    Valkey::new(&ValkeyUrl::parse(url).unwrap()).unwrap()
}

fn bitcoin() -> SourcedInstrument {
    sourced(&sample("BTC-USD", "Bitcoin", InstrumentClass::Crypto))
}

#[tokio::test]
async fn a_quote_goes_out_as_a_tick_and_stays_as_the_latest_quote_for_7_days() {
    let container = ValkeyContainer::start().await;
    let valkey = valkey(container.url());
    let mut fanout = valkey.fanout().unwrap();
    let next = async |fanout: &mut barras_adapter_redis::Fanout| {
        tokio::time::timeout(Duration::from_secs(30), fanout.next())
            .await
            .expect("the fan-out said nothing")
            .unwrap()
    };
    assert!(matches!(next(&mut fanout).await, FanoutEvent::Subscribed));
    let bitcoin = bitcoin();

    ValkeyQuotePublisher::new(valkey.clone())
        .publish(&bitcoin, &sample_quote(bitcoin.id, 88_250, AT))
        .await
        .unwrap();

    let FanoutEvent::Tick(tick) = next(&mut fanout).await else {
        panic!("not a tick");
    };
    assert_eq!(tick.symbol, "BTC-USD");
    assert_eq!(tick.at, AT);
    assert_eq!(tick.data["price"], "88250");
    assert_eq!(tick.data["currency"], "USD");
    let latest: Vec<Option<Tick>> = valkey.latest_values().quotes(&["BTC-USD"]).await.unwrap();
    assert_eq!(latest, [Some(tick)]);
    let ttl: u64 = container
        .cli(&["PTTL", "barras:rt:quote:BTC-USD"])
        .trim()
        .parse()
        .unwrap();
    let week = 7 * 24 * 60 * 60 * 1_000;
    assert!((week - 60_000..=week).contains(&ttl), "{ttl}");
}

#[tokio::test]
async fn a_valkey_that_does_not_answer_is_markets_unavailable() {
    let bitcoin = bitcoin();
    let publisher =
        ValkeyQuotePublisher::new(valkey(&format!("redis://127.0.0.1:{}", closed_port())));

    let error = publisher
        .publish(&bitcoin, &sample_quote(bitcoin.id, 88_250, AT))
        .await
        .unwrap_err();

    assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
}
