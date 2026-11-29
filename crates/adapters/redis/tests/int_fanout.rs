//! The node's subscription against a real Valkey, in a container of each test's own: each message
//! of the three channels yielded once, a message it cannot read skipped, and the subscription back
//! after a restart and after an outage longer than redis-rs's default retries.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // an integration test: a step that fails must fail the test

use std::time::{Duration, Instant};

use barras_adapter_redis::{Fanout, FanoutEvent, Tick, Trend, UserEvent, Valkey, ValkeyUrl};
use barras_kernel::UserId;
use barras_testkit::ValkeyContainer;
use serde_json::json;
use time::OffsetDateTime;

fn client(container: &ValkeyContainer) -> Valkey {
    Valkey::new(&ValkeyUrl::parse(container.url()).unwrap()).unwrap()
}

fn at(ms: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).unwrap()
}

fn tick(n: i64) -> Tick {
    Tick {
        symbol: "BTC-COP".to_owned(),
        at: at(1_795_887_455_087 + n),
        data: json!({ "price": format!("{n}.5") }),
    }
}

/// What the fanout yields within `limit`, or `None`.
async fn next_within(fanout: &mut Fanout, limit: Duration) -> Option<FanoutEvent> {
    tokio::time::timeout(limit, fanout.next())
        .await
        .ok()
        .map(Option::unwrap)
}

/// A fanout whose subscription is up.
async fn subscribed(valkey: &Valkey) -> Fanout {
    let mut fanout = valkey.fanout().unwrap();
    assert_eq!(
        next_within(&mut fanout, Duration::from_secs(5)).await,
        Some(FanoutEvent::Subscribed)
    );
    fanout
}

#[tokio::test]
async fn each_message_of_the_three_channels_is_yielded_once() {
    let container = ValkeyContainer::start().await;
    let valkey = client(&container);
    let mut fanout = subscribed(&valkey).await;
    let user = UserId::generate();
    let trend = Trend {
        at: at(-1),
        data: json!([{ "symbol": "BTC-COP", "score": 3 }]),
    };
    let event = UserEvent {
        kind: "plan.changed".to_owned(),
        at: at(1_795_887_455_087),
        data: json!({}),
    };

    valkey.publish_tick(&tick(1)).await.unwrap();
    valkey.publish_trend(&trend).await.unwrap();
    let id = valkey.event_log().append(user, &event).await.unwrap();

    let second = Duration::from_secs(1);
    assert_eq!(
        next_within(&mut fanout, second).await,
        Some(FanoutEvent::Tick(tick(1)))
    );
    assert_eq!(
        next_within(&mut fanout, second).await,
        Some(FanoutEvent::Trend(trend))
    );
    assert_eq!(
        next_within(&mut fanout, second).await,
        Some(FanoutEvent::UserEvent { user, id })
    );
    assert_eq!(
        next_within(&mut fanout, Duration::from_millis(200)).await,
        None
    );
}

#[tokio::test]
async fn a_message_the_fanout_cannot_read_is_skipped() {
    let container = ValkeyContainer::start().await;
    let valkey = client(&container);
    let mut fanout = subscribed(&valkey).await;

    for (channel, payload) in [
        ("barras:rt:ticks", "not json"),
        ("barras:rt:trends", "{}"),
        ("barras:rt:user", "someone 1-0"),
    ] {
        container.cli(&["PUBLISH", channel, payload]);
    }
    valkey.publish_tick(&tick(2)).await.unwrap();

    assert_eq!(
        next_within(&mut fanout, Duration::from_secs(1)).await,
        Some(FanoutEvent::Tick(tick(2)))
    );
}

#[tokio::test]
async fn a_fanout_taken_while_valkey_is_down_subscribes_once_it_is_up() {
    let container = ValkeyContainer::start_restartable().await;
    let valkey = client(&container);
    container.stop().await;
    let mut fanout = valkey.fanout().unwrap();

    assert_eq!(next_within(&mut fanout, Duration::from_secs(2)).await, None);
    container.start_again().await;

    assert_eq!(
        next_within(&mut fanout, Duration::from_secs(5)).await,
        Some(FanoutEvent::Subscribed)
    );
    valkey.publish_tick(&tick(3)).await.unwrap();
    assert_eq!(
        next_within(&mut fanout, Duration::from_secs(1)).await,
        Some(FanoutEvent::Tick(tick(3)))
    );
}

/// Stops Valkey for `outage`, starts it again, and checks that the subscription says it is back
/// within a few seconds, without the fanout being awaited meanwhile, and carries messages again.
async fn back_after(outage: Duration) {
    let container = ValkeyContainer::start_restartable().await;
    let valkey = client(&container);
    let mut fanout = subscribed(&valkey).await;

    container.stop().await;
    tokio::time::sleep(outage).await;
    container.start_again().await;
    let started = Instant::now();

    // Before the fanout's own attempt, five seconds after the drop: redis-rs subscribed again.
    assert_eq!(
        next_within(&mut fanout, Duration::from_secs(4)).await,
        Some(FanoutEvent::Subscribed)
    );
    assert!(started.elapsed() < Duration::from_secs(4));
    valkey.publish_tick(&tick(4)).await.unwrap();
    assert_eq!(
        next_within(&mut fanout, Duration::from_secs(1)).await,
        Some(FanoutEvent::Tick(tick(4)))
    );
}

#[tokio::test]
async fn the_subscription_is_back_after_a_restart() {
    back_after(Duration::ZERO).await;
}

#[tokio::test]
async fn the_subscription_is_back_after_an_outage_longer_than_redis_rs_s_default_retries() {
    // redis-rs gives up after six retries, 6 to 13 seconds (plan, appendix A.1).
    back_after(Duration::from_secs(15)).await;
}
