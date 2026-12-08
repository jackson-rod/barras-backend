//! The node's subscription against a real Valkey, in a container of each test's own: each message
//! of the three channels yielded once, a message it cannot read skipped, and the subscription said
//! to drop, then back, after a restart and after an outage longer than redis-rs's default retries.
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

/// That messages flow again: a tick, and a user's new event.
async fn carries_messages(valkey: &Valkey, fanout: &mut Fanout, n: i64) {
    let user = UserId::generate();
    let event = UserEvent {
        kind: "goal.changed".to_owned(),
        at: at(1_795_887_455_087),
        data: json!({}),
    };
    valkey.publish_tick(&tick(n)).await.unwrap();
    let id = valkey.event_log().append(user, &event).await.unwrap();

    let second = Duration::from_secs(1);
    assert_eq!(
        next_within(fanout, second).await,
        Some(FanoutEvent::Tick(tick(n)))
    );
    assert_eq!(
        next_within(fanout, second).await,
        Some(FanoutEvent::UserEvent { user, id })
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

    // The fanout sends the subscription itself five seconds after it reads the drop, which it
    // reads only now, since nothing awaited it meanwhile: a `Subscribed` within 4.8 seconds is
    // redis-rs's own, which a busy machine may take seconds to make.
    let own = Duration::from_millis(4800);
    assert_eq!(
        next_within(&mut fanout, own).await,
        Some(FanoutEvent::Dropped)
    );
    assert_eq!(
        next_within(&mut fanout, own).await,
        Some(FanoutEvent::Subscribed)
    );
    assert!(started.elapsed() < own, "{:?}", started.elapsed());
    carries_messages(&valkey, &mut fanout, 4).await;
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

#[tokio::test]
async fn a_connection_that_stops_answering_is_made_again() {
    let container = ValkeyContainer::start().await;
    let valkey = client(&container);
    let mut fanout = subscribed(&valkey).await;

    // Frozen, Valkey keeps the connection open and answers nothing, as a connection that died
    // without a FIN or a RST does; once it runs again, the old connection would work again too,
    // so only a new subscription says `Subscribed`.
    container.pause().await;
    // The fanout pings every five seconds and waits one for the answer.
    assert_eq!(
        next_within(&mut fanout, Duration::from_secs(7)).await,
        Some(FanoutEvent::Dropped)
    );
    container.unpause().await;

    assert_eq!(
        next_within(&mut fanout, Duration::from_secs(5)).await,
        Some(FanoutEvent::Subscribed)
    );
    carries_messages(&valkey, &mut fanout, 5).await;
}

#[tokio::test]
async fn a_fanout_not_read_fast_enough_says_so_and_goes_on_with_the_newest() {
    let container = ValkeyContainer::start().await;
    let valkey = client(&container);
    let mut fanout = subscribed(&valkey).await;
    let published = i64::try_from(Fanout::CAPACITY).unwrap() + 100;

    for n in 0..published {
        valkey.publish_tick(&tick(n)).await.unwrap();
    }

    let second = Duration::from_secs(1);
    assert_eq!(
        next_within(&mut fanout, second).await,
        Some(FanoutEvent::Subscribed)
    );
    let mut last = None;
    while let Some(event) = next_within(&mut fanout, Duration::from_millis(300)).await {
        last = Some(event);
    }
    assert_eq!(last, Some(FanoutEvent::Tick(tick(published - 1))));
}
