//! The users' event streams against a real Valkey, in a container of each test's own: an append
//! kept, capped, expiring and announced; a replay from an id; and every case where the client must
//! refetch instead.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // an integration test: a step that fails must fail the test

use std::num::NonZeroUsize;
use std::time::Duration;

use barras_adapter_redis::{
    EventId, EventLog, Replay, ReplayStart, ResyncReason, StoredEvent, UserEvent, Valkey, ValkeyUrl,
};
use barras_kernel::UserId;
use barras_testkit::ValkeyContainer;
use redis::aio::{ConnectionManager, ConnectionManagerConfig};
use redis::{PushInfo, PushKind, Value};
use serde_json::json;
use time::OffsetDateTime;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// A day, in milliseconds: how long a stream lives after its last event.
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn event_log(container: &ValkeyContainer) -> EventLog {
    Valkey::new(&ValkeyUrl::parse(container.url()).unwrap())
        .unwrap()
        .event_log()
}

fn user() -> UserId {
    UserId::generate()
}

fn stream(user: UserId) -> String {
    format!("barras:rt:user:{user}")
}

fn limit(count: usize) -> NonZeroUsize {
    NonZeroUsize::new(count).unwrap()
}

/// An event of the given type, at a time kept to the millisecond, as the stream keeps it.
fn event(kind: &str, n: i64) -> UserEvent {
    UserEvent {
        kind: kind.to_owned(),
        at: OffsetDateTime::from_unix_timestamp_nanos(
            i128::from(1_795_887_455_087 + n) * 1_000_000,
        )
        .unwrap(),
        data: json!({ "n": n, "text": "a b \"c\"" }),
    }
}

async fn append_many(log: &EventLog, user: UserId, count: i64) -> Vec<EventId> {
    let mut ids = Vec::new();
    for n in 0..count {
        ids.push(log.append(user, &event("goal.changed", n)).await.unwrap());
    }
    ids
}

/// A subscriber to `channel` of the test's own, with redis-rs itself: the adapter's fanout is
/// tested on its own. The subscription lasts as long as the connection the test keeps.
async fn subscriber(
    container: &ValkeyContainer,
    channel: &str,
) -> (ConnectionManager, UnboundedReceiver<PushInfo>) {
    let (sender, pushes) = unbounded_channel();
    let client = redis::Client::open(format!("{}?protocol=resp3", container.url())).unwrap();
    let mut manager = ConnectionManager::new_with_config(
        client,
        ConnectionManagerConfig::new().set_push_sender(sender),
    )
    .await
    .unwrap();
    manager.subscribe(channel).await.unwrap();
    (manager, pushes)
}

/// The payload of the next message `pushes` receives, within a second.
async fn next_message(pushes: &mut UnboundedReceiver<PushInfo>) -> String {
    loop {
        let push = tokio::time::timeout(Duration::from_secs(1), pushes.recv())
            .await
            .expect("no message within a second")
            .unwrap();
        if push.kind == PushKind::Message {
            let Value::BulkString(payload) = &push.data[1] else {
                panic!("{push:?}");
            };
            return String::from_utf8(payload.clone()).unwrap();
        }
    }
}

#[tokio::test]
async fn an_append_is_kept_expiring_a_day_later_and_announced_with_its_id() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let (_subscription, mut announced) = subscriber(&container, "barras:rt:user").await;
    let user = user();

    let id = log.append(user, &event("plan.changed", 1)).await.unwrap();

    assert_eq!(next_message(&mut announced).await, format!("{user} {id}"));
    assert_eq!(container.cli(&["XLEN", &stream(user)]), "1");
    let ttl: i64 = container.cli(&["PTTL", &stream(user)]).parse().unwrap();
    assert!(ttl > DAY_MS - 60_000 && ttl <= DAY_MS, "{ttl}");
    let entry = container.cli(&["XRANGE", &stream(user), "-", "+"]);
    assert_eq!(
        entry,
        format!(
            "{id}\ntype\nplan.changed\nts\n1795887455088\ndata\n{{\"n\":1,\"text\":\"a b \\\"c\\\"\"}}"
        )
    );
}

#[tokio::test]
async fn each_append_refreshes_the_expiry_and_ids_grow() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();
    let first = log.append(user, &event("a", 0)).await.unwrap();
    container.cli(&["PEXPIRE", &stream(user), "5000"]);

    let second = log.append(user, &event("a", 1)).await.unwrap();

    assert!(first < second, "{first} {second}");
    let ttl: i64 = container.cli(&["PTTL", &stream(user)]).parse().unwrap();
    assert!(ttl > DAY_MS - 60_000, "{ttl}");
}

#[tokio::test]
async fn a_stream_keeps_about_the_last_thousand_events() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();

    append_many(&log, user, 1500).await;

    let length: usize = container.cli(&["XLEN", &stream(user)]).parse().unwrap();
    assert!((1000..1200).contains(&length), "{length}");
}

#[tokio::test]
async fn a_replay_answers_the_events_after_an_id_oldest_first() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();
    let ids = append_many(&log, user, 5).await;

    let replay = log
        .replay(user, ReplayStart::After(ids[1]), limit(100))
        .await
        .unwrap();

    let expected: Vec<StoredEvent> = (2..5)
        .map(|n| StoredEvent {
            id: ids[n],
            event: event("goal.changed", i64::try_from(n).unwrap()),
        })
        .collect();
    assert_eq!(replay, Replay::Events(expected));
}

#[tokio::test]
async fn a_replay_at_an_id_includes_it_and_stops_at_its_limit() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();
    let ids = append_many(&log, user, 5).await;

    let at = log
        .replay(user, ReplayStart::At(ids[3]), limit(100))
        .await
        .unwrap();
    let limited = log
        .replay(user, ReplayStart::After(ids[0]), limit(2))
        .await
        .unwrap();

    let ids_of = |replay: Replay| match replay {
        Replay::Events(events) => events.iter().map(|stored| stored.id).collect::<Vec<_>>(),
        Replay::Resync(reason) => panic!("{reason:?}"),
    };
    assert_eq!(ids_of(at), [ids[3], ids[4]]);
    assert_eq!(ids_of(limited), [ids[1], ids[2]]);
}

#[tokio::test]
async fn a_replay_after_the_last_id_answers_nothing() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();
    let ids = append_many(&log, user, 3).await;

    let replay = log
        .replay(user, ReplayStart::After(ids[2]), limit(100))
        .await
        .unwrap();

    assert_eq!(replay, Replay::Events(vec![]));
}

#[tokio::test]
async fn an_id_older_than_what_the_stream_keeps_is_resynced() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();
    let ids = append_many(&log, user, 1500).await;

    let replay = log
        .replay(user, ReplayStart::After(ids[10]), limit(100))
        .await
        .unwrap();
    let recent = log
        .replay(user, ReplayStart::After(ids[1400]), limit(1000))
        .await
        .unwrap();

    assert_eq!(replay, Replay::Resync(ResyncReason::OlderThanTheStream));
    let Replay::Events(events) = recent else {
        panic!("{recent:?}");
    };
    assert_eq!(events.len(), 99);
}

#[tokio::test]
async fn an_id_newer_than_the_last_one_is_resynced() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();
    let ids = append_many(&log, user, 3).await;
    let later = EventId::new(ids[2].ms() + 1, 0);

    for start in [ReplayStart::After(later), ReplayStart::At(later)] {
        let replay = log.replay(user, start, limit(100)).await.unwrap();

        assert_eq!(
            replay,
            Replay::Resync(ResyncReason::NewerThanItsLast),
            "{start:?}"
        );
    }
}

#[tokio::test]
async fn an_id_of_a_stream_that_was_lost_and_made_again_is_resynced() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();
    let old = append_many(&log, user, 3).await;
    // As when the stream expired, or Valkey restarted without persistence.
    container.cli(&["DEL", &stream(user)]);
    let new = append_many(&log, user, 2).await;

    let replay = log
        .replay(user, ReplayStart::After(old[1]), limit(100))
        .await
        .unwrap();
    let current = log
        .replay(user, ReplayStart::After(new[0]), limit(100))
        .await
        .unwrap();

    assert_eq!(replay, Replay::Resync(ResyncReason::Recreated));
    assert!(matches!(current, Replay::Events(events) if events.len() == 1));
}

#[tokio::test]
async fn a_user_without_a_stream_is_resynced() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();
    let ids = append_many(&log, user, 2).await;
    container.cli(&["DEL", &stream(user)]);

    let gone = log
        .replay(user, ReplayStart::After(ids[1]), limit(100))
        .await
        .unwrap();
    let never = log
        .replay(UserId::generate(), ReplayStart::After(ids[1]), limit(100))
        .await
        .unwrap();

    assert_eq!(gone, Replay::Resync(ResyncReason::NoStream));
    assert_eq!(never, Replay::Resync(ResyncReason::NoStream));
}

#[tokio::test]
async fn the_scripts_are_loaded_again_after_valkey_forgets_them() {
    let container = ValkeyContainer::start().await;
    let log = event_log(&container);
    let user = user();
    let first = log.append(user, &event("a", 0)).await.unwrap();
    // As after a restart without persistence.
    container.cli(&["SCRIPT", "FLUSH"]);

    let second = log.append(user, &event("a", 1)).await.unwrap();
    let replay = log
        .replay(user, ReplayStart::After(first), limit(10))
        .await
        .unwrap();

    assert!(matches!(replay, Replay::Events(events) if events[0].id == second));
}
