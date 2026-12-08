//! A user's events (spec §6.6; §15, risk 4), on a fake socket and tokio's paused clock: the join
//! before any replay, the replay after `lastEventId` in pages, every resync, the duplicates
//! dropped, one read of the history per notification, and the close with 4008 of a connection
//! that cannot keep up.

use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::Message;
use barras_kernel::UserId;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::ports::{EventId, FeedEvent, ReplayStart};
use crate::session::{Admission, Ending, Limits, Timings};
use crate::tests::fake_socket::{FakeClient, start_session};
use crate::tests::fakes::{ALICE, BOB, Fixture, HistoryCall};

/// Long enough for anything a session would send of itself, short of a ping.
const QUIET: Duration = Duration::from_secs(1);

/// A session of `fixture`'s gateway, authenticated with `token`, resuming after
/// `last_event_id` when given.
async fn connect(
    fixture: &Fixture,
    token: &str,
    last_event_id: Option<&str>,
) -> (FakeClient, JoinHandle<Ending>) {
    let (mut client, session) = start_session(fixture, Admission::Open);
    let mut auth = json!({ "type": "auth", "token": token });
    if let Some(id) = last_event_id {
        auth["lastEventId"] = json!(id);
    }
    client.send_json(auth);
    assert_eq!(client.next_json().await["type"], "ready");
    (client, session)
}

/// Appends an event of `kind` to `user`'s history and tells the gateway, as the Valkey adapter's
/// append does; answers its id.
async fn appended(fixture: &Fixture, user: UserId, kind: &str) -> EventId {
    let id = fixture.history.append(user, kind);
    fixture.publish(FeedEvent::UserEvent { user, id }).await;
    id
}

/// The id of the next frame, which must be one of the user's events.
async fn next_event(client: &mut FakeClient) -> String {
    let event = client.next_json().await;
    let kind = event["type"].as_str().unwrap_or_default();
    assert!(
        !["ready", "error", "resync", "tick", "trend"].contains(&kind),
        "not a user's event: {event}"
    );
    event["id"].as_str().unwrap().to_owned()
}

/// The ids of the next `count` frames, which must be the user's events.
async fn next_events(client: &mut FakeClient, count: usize) -> Vec<String> {
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        ids.push(next_event(client).await);
    }
    ids
}

fn ids(ids: &[EventId]) -> Vec<String> {
    ids.iter().map(ToString::to_string).collect()
}

/// Checks that the session sends nothing for a while: what it was handed is all dealt with.
async fn silent(client: &mut FakeClient) {
    let next = tokio::time::timeout(QUIET, client.next()).await;
    assert!(next.is_err(), "the session sent {next:?}");
}

async fn resync(client: &mut FakeClient) {
    let event = client.next_json().await;
    assert_eq!(event["type"], "resync", "{event}");
    assert_eq!(event["data"], json!({}));
}

#[tokio::test(start_paused = true)]
async fn a_connection_gets_each_new_event_of_its_user_and_none_from_before() {
    let fixture = Fixture::new().await;
    fixture.history.append(fixture.alice, "goal.created");
    fixture.history.append(fixture.alice, "goal.updated");
    let (mut client, _session) = connect(&fixture, ALICE, None).await;

    let id = appended(&fixture, fixture.alice, "plan.changed").await;
    appended(&fixture, fixture.bob, "plan.changed").await;

    let event = client.next_json().await;
    assert_eq!(event["id"], id.to_string());
    assert_eq!(event["type"], "plan.changed");
    assert_eq!(event["ts"], "2027-01-15T08:00:00.000Z");
    assert_eq!(event["data"], json!({ "what": "plan.changed" }));
    silent(&mut client).await;
    assert_eq!(fixture.sent("user"), 1);
}

#[tokio::test(start_paused = true)]
async fn a_last_event_id_replays_every_event_after_it_in_order_then_the_new_ones() {
    let fixture = Fixture::new().await;
    let history: Vec<EventId> = (0..5)
        .map(|n| fixture.history.append(fixture.alice, &format!("e{n}")))
        .collect();
    let (mut client, _session) = connect(&fixture, ALICE, Some(&history[1].to_string())).await;

    assert_eq!(next_events(&mut client, 3).await, ids(&history[2..]));
    let new = appended(&fixture, fixture.alice, "e5").await;

    assert_eq!(next_event(&mut client).await, new.to_string());
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_user_without_history_gets_every_event_from_the_first() {
    let fixture = Fixture::new().await;
    let (mut client, _session) = connect(&fixture, ALICE, None).await;

    let first = appended(&fixture, fixture.alice, "goal.created").await;

    assert_eq!(next_event(&mut client).await, first.to_string());
    let replays = fixture.history.replays();
    assert_eq!(
        replays.last(),
        Some(&HistoryCall::Replay {
            user: fixture.alice,
            start: ReplayStart::First,
            max: 100,
        })
    );
}

#[tokio::test(start_paused = true)]
async fn the_connection_joins_before_its_replay_so_nothing_appended_meanwhile_is_lost() {
    let fixture = Fixture::new().await;
    let history: Vec<EventId> = (0..3)
        .map(|n| fixture.history.append(fixture.alice, &format!("e{n}")))
        .collect();
    fixture.history.hold();
    let (mut client, _session) = connect(&fixture, ALICE, Some(&history[0].to_string())).await;
    // The replay has read the history, and is held before it answers.
    fixture.history.replays_asked(1).await;

    let meanwhile = appended(&fixture, fixture.alice, "e3").await;
    fixture.history.release();
    fixture.history.release();

    assert_eq!(
        next_events(&mut client, 3).await,
        ids(&[history[1], history[2], meanwhile])
    );
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn an_event_both_the_replay_and_the_live_delivery_hand_over_is_sent_once() {
    let fixture = Fixture::new().await;
    let first = fixture.history.append(fixture.alice, "e0");
    let second = fixture.history.append(fixture.alice, "e1");
    let (mut phone, _phone_session) = connect(&fixture, ALICE, None).await;
    // Appended, but its notification is still on its way.
    let third = fixture.history.append(fixture.alice, "e2");
    let (mut tablet, _tablet_session) = connect(&fixture, ALICE, Some(&first.to_string())).await;
    assert_eq!(next_events(&mut tablet, 2).await, ids(&[second, third]));

    fixture
        .publish(FeedEvent::UserEvent {
            user: fixture.alice,
            id: third,
        })
        .await;

    // The phone stood at the second event, so the hub hands the third to every live
    // connection, the tablet included, which sent it already.
    assert_eq!(next_event(&mut phone).await, third.to_string());
    silent(&mut tablet).await;
    silent(&mut phone).await;
}

#[tokio::test(start_paused = true)]
async fn a_notification_reads_the_history_once_for_every_connection_of_its_user() {
    let fixture = Fixture::new().await;
    fixture.history.append(fixture.alice, "e0");
    let mut clients = Vec::new();
    for _ in 0..3 {
        clients.push(connect(&fixture, ALICE, None).await);
    }
    let (mut bob, _bob_session) = connect(&fixture, BOB, None).await;
    silent(&mut bob).await;
    let before = fixture.history.replays().len();

    let id = appended(&fixture, fixture.alice, "e1").await;

    for (client, _) in &mut clients {
        assert_eq!(next_event(client).await, id.to_string());
    }
    assert_eq!(fixture.history.replays().len(), before + 1);
    silent(&mut bob).await;
}

#[tokio::test(start_paused = true)]
async fn a_notification_of_an_event_the_connections_were_handed_already_reads_nothing() {
    let fixture = Fixture::new().await;
    let (mut client, _session) = connect(&fixture, ALICE, None).await;
    let first = fixture.history.append(fixture.alice, "e0");
    let second = fixture.history.append(fixture.alice, "e1");
    fixture
        .publish(FeedEvent::UserEvent {
            user: fixture.alice,
            id: second,
        })
        .await;
    assert_eq!(next_events(&mut client, 2).await, ids(&[first, second]));
    let before = fixture.history.replays().len();

    fixture
        .publish(FeedEvent::UserEvent {
            user: fixture.alice,
            id: first,
        })
        .await;
    silent(&mut client).await;

    assert_eq!(fixture.history.replays().len(), before);
}

#[tokio::test(start_paused = true)]
async fn a_replay_of_many_events_comes_in_pages_and_waits_for_a_slow_client() {
    let fixture = Fixture::new().await;
    let history: Vec<EventId> = (0..300)
        .map(|n| fixture.history.append(fixture.alice, &format!("e{n}")))
        .collect();
    let (mut client, session) = connect(&fixture, ALICE, Some(&history[0].to_string())).await;
    client.slow(Duration::from_millis(10));

    assert_eq!(next_events(&mut client, 299).await, ids(&history[1..]));
    silent(&mut client).await;

    assert!(!session.is_finished());
    let pages: Vec<(ReplayStart, usize)> = fixture
        .history
        .replays()
        .into_iter()
        .map(|call| match call {
            HistoryCall::Replay { start, max, .. } => (start, max),
            HistoryCall::LastId(_) => unreachable!(),
        })
        .collect();
    assert_eq!(
        pages,
        [
            (ReplayStart::After(history[0]), 100),
            (ReplayStart::After(history[100]), 100),
            (ReplayStart::After(history[200]), 100),
        ]
    );
    assert_eq!(fixture.closes("4008"), 0);
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_cannot_keep_up_with_live_events_is_closed_with_4008_and_resumes() {
    let fixture = Fixture::new().await;
    let (mut slow, slow_session) = connect(&fixture, ALICE, None).await;
    let (mut fast, _fast_session) = connect(&fixture, ALICE, None).await;
    slow.slow(Duration::from_secs(1));

    let mut appended_ids = Vec::new();
    for n in 0..300 {
        appended_ids.push(appended(&fixture, fixture.alice, &format!("e{n}")).await);
    }

    assert_eq!(next_events(&mut fast, 300).await, ids(&appended_ids));
    let mut received = Vec::new();
    let close = loop {
        match slow.next().await {
            Some(Message::Text(text)) => {
                let event: Value = serde_json::from_str(text.as_str()).unwrap();
                received.push(event["id"].as_str().unwrap().to_owned());
            }
            Some(Message::Close(Some(close))) => break close,
            other => panic!("expected an event or the close, got {other:?}"),
        }
    };
    assert_eq!(close.code, 4008);
    slow.answer_close();
    assert_eq!(
        slow_session.await.unwrap(),
        Ending::Closed(crate::close::CloseReason::FellBehind)
    );
    assert!(received.len() < 300, "{}", received.len());
    assert_eq!(received, ids(&appended_ids[..received.len()]));

    let last = received.last().cloned();
    let (mut resumed, _session) = connect(&fixture, ALICE, last.as_deref()).await;
    let rest = 300 - received.len();
    assert_eq!(
        next_events(&mut resumed, rest).await,
        ids(&appended_ids[received.len()..])
    );
    silent(&mut resumed).await;
    assert_eq!(fixture.closes("4008"), 1);
}

#[tokio::test(start_paused = true)]
async fn a_last_event_id_older_than_the_history_keeps_is_answered_resync() {
    let fixture = Fixture::new().await;
    let history: Vec<EventId> = (0..5)
        .map(|n| fixture.history.append(fixture.alice, &format!("e{n}")))
        .collect();
    fixture.history.trim(fixture.alice, 2);
    let (mut client, _session) = connect(&fixture, ALICE, Some(&history[0].to_string())).await;

    resync(&mut client).await;
    let new = appended(&fixture, fixture.alice, "e5").await;

    assert_eq!(next_event(&mut client).await, new.to_string());
    silent(&mut client).await;
    assert_eq!(fixture.sent("resync"), 1);
}

#[tokio::test(start_paused = true)]
async fn a_last_event_id_newer_than_the_historys_last_is_answered_resync() {
    let fixture = Fixture::new().await;
    let last = fixture.history.append(fixture.alice, "e0");
    let newer = EventId::new(last.ms() + 1000, 0);
    let (mut client, _session) = connect(&fixture, ALICE, Some(&newer.to_string())).await;

    resync(&mut client).await;
    let new = appended(&fixture, fixture.alice, "e1").await;

    assert_eq!(next_event(&mut client).await, new.to_string());
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_last_event_id_of_a_history_made_again_since_is_answered_resync() {
    let fixture = Fixture::new().await;
    let old = fixture.history.append(fixture.alice, "e0");
    fixture.history.delete(fixture.alice);
    fixture.history.append(fixture.alice, "f0");
    fixture.history.append(fixture.alice, "f1");
    let (mut client, _session) = connect(&fixture, ALICE, Some(&old.to_string())).await;

    resync(&mut client).await;
    let new = appended(&fixture, fixture.alice, "f2").await;

    assert_eq!(next_event(&mut client).await, new.to_string());
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_last_event_id_of_a_user_without_history_is_answered_resync_and_the_first_event_comes() {
    let fixture = Fixture::new().await;
    let (mut client, _session) = connect(&fixture, ALICE, Some("1800000000000-0")).await;

    resync(&mut client).await;
    let first = appended(&fixture, fixture.alice, "e0").await;

    assert_eq!(next_event(&mut client).await, first.to_string());
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_last_event_id_that_is_no_event_id_is_answered_resync_and_starts_now() {
    for not_an_id in ["0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b", "", "17"] {
        let fixture = Fixture::new().await;
        fixture.history.append(fixture.alice, "e0");
        let (mut client, _session) = connect(&fixture, ALICE, Some(not_an_id)).await;

        resync(&mut client).await;
        let new = appended(&fixture, fixture.alice, "e1").await;

        assert_eq!(
            next_event(&mut client).await,
            new.to_string(),
            "{not_an_id:?}"
        );
        silent(&mut client).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_resync_while_live_moves_every_connection_to_the_historys_last() {
    let fixture = Fixture::new().await;
    fixture.history.append(fixture.alice, "e0");
    let (mut phone, _phone_session) = connect(&fixture, ALICE, None).await;
    let (mut tablet, _tablet_session) = connect(&fixture, ALICE, None).await;
    // The history expired and was made again, and no notification reached the node meanwhile.
    fixture.history.delete(fixture.alice);
    fixture.history.append(fixture.alice, "f0");

    let made_again = appended(&fixture, fixture.alice, "f1").await;
    for client in [&mut phone, &mut tablet] {
        resync(client).await;
    }
    let next = appended(&fixture, fixture.alice, "f2").await;

    for client in [&mut phone, &mut tablet] {
        assert_eq!(next_event(client).await, next.to_string());
        silent(client).await;
    }
    assert!(made_again < next);
}

#[tokio::test(start_paused = true)]
async fn a_history_that_cannot_be_read_is_read_again_later_and_later() {
    let fixture = Fixture::new().await;
    let first = fixture.history.append(fixture.alice, "e0");
    let second = fixture.history.append(fixture.alice, "e1");
    fixture.history.fail(true);
    let (mut client, _session) = connect(&fixture, ALICE, Some(&first.to_string())).await;

    fixture.history.replays_asked(4).await;
    fixture.history.fail(false);

    assert_eq!(next_event(&mut client).await, second.to_string());
    let asked_at = fixture.history.replay_times(fixture.alice);
    let waits: Vec<Duration> = asked_at.windows(2).map(|pair| pair[1] - pair[0]).collect();
    // Each wait is drawn between half of its step and all of it: 1, 2, 4, then 8 seconds.
    for (wait, step) in waits.iter().zip([1, 2, 4, 8]) {
        let step = Duration::from_secs(step);
        assert!(*wait >= step / 2 && *wait <= step, "{waits:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_node_subscribing_again_starts_a_hubs_backoff_over_with_a_read_within_a_second() {
    let fixture = Fixture::new().await;
    let first = fixture.history.append(fixture.alice, "e0");
    let second = fixture.history.append(fixture.alice, "e1");
    fixture.history.fail(true);
    let (mut client, _session) = connect(&fixture, ALICE, Some(&first.to_string())).await;
    // Five reads failed: the hub would wait 8 to 16 seconds before the sixth.
    fixture.history.replays_asked(5).await;
    let subscribed_at = tokio::time::Instant::now();

    fixture.publish(FeedEvent::Subscribed).await;

    fixture.history.replays_asked(7).await;
    let reads = fixture.history.replay_times(fixture.alice);
    let first_read = reads[5] - subscribed_at;
    assert!(first_read <= Duration::from_secs(1), "{first_read:?}");
    // The sixth read failed too: the next waits the backoff's first step again.
    let wait = reads[6] - reads[5];
    assert!(
        wait >= Duration::from_millis(500) && wait <= Duration::from_secs(1),
        "{wait:?}"
    );
    fixture.history.fail(false);
    assert_eq!(next_event(&mut client).await, second.to_string());
}

#[tokio::test(start_paused = true)]
async fn the_hubs_of_two_users_retry_at_their_own_times() {
    let fixture = Fixture::new().await;
    let alices = fixture.history.append(fixture.alice, "a0");
    let bobs = fixture.history.append(fixture.bob, "b0");
    fixture.history.fail(true);
    let _alice = connect(&fixture, ALICE, Some(&alices.to_string())).await;
    let _bob = connect(&fixture, BOB, Some(&bobs.to_string())).await;

    fixture.history.replays_asked(4).await;

    let alices = fixture.history.replay_times(fixture.alice);
    let bobs = fixture.history.replay_times(fixture.bob);
    assert_eq!(alices[0], bobs[0]);
    assert_ne!(alices[1], bobs[1]);
}

#[tokio::test(start_paused = true)]
async fn when_the_node_subscribes_again_every_connection_replays_what_it_missed() {
    let fixture = Fixture::new().await;
    let first = fixture.history.append(fixture.alice, "e0");
    let (mut phone, _phone_session) = connect(&fixture, ALICE, None).await;
    let (mut tablet, _tablet_session) = connect(&fixture, ALICE, Some(&first.to_string())).await;
    let (mut bob, _bob_session) = connect(&fixture, BOB, None).await;
    silent(&mut tablet).await;
    // Published while the node's subscription was down: no notification reached it.
    let missed: Vec<EventId> = (1..4)
        .map(|n| fixture.history.append(fixture.alice, &format!("e{n}")))
        .collect();
    let bobs = fixture.history.append(fixture.bob, "b0");

    fixture.publish(FeedEvent::Subscribed).await;

    for client in [&mut phone, &mut tablet] {
        assert_eq!(next_events(client, 3).await, ids(&missed));
        silent(client).await;
    }
    assert_eq!(next_event(&mut bob).await, bobs.to_string());
    silent(&mut bob).await;
}

#[tokio::test(start_paused = true)]
async fn the_replay_after_the_subscription_comes_back_comes_in_pages() {
    let fixture = Fixture::new().await;
    let (mut client, session) = connect(&fixture, ALICE, None).await;
    silent(&mut client).await;
    let missed: Vec<EventId> = (0..250)
        .map(|n| fixture.history.append(fixture.alice, &format!("e{n}")))
        .collect();
    client.slow(Duration::from_millis(10));

    fixture.publish(FeedEvent::Subscribed).await;

    assert_eq!(next_events(&mut client, 250).await, ids(&missed));
    silent(&mut client).await;
    assert!(!session.is_finished());
    let reads: Vec<(ReplayStart, usize)> = fixture
        .history
        .replays()
        .into_iter()
        .filter_map(|call| match call {
            HistoryCall::Replay { start, max, .. } => Some((start, max)),
            HistoryCall::LastId(_) => None,
        })
        .collect();
    // Three pages, then one read of the live connections past where the pages ended, since a
    // read in flight would have missed what came while the subscription was down.
    assert_eq!(
        reads,
        [
            (ReplayStart::First, 100),
            (ReplayStart::After(missed[99]), 100),
            (ReplayStart::After(missed[199]), 100),
            (ReplayStart::After(missed[249]), 100),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn the_replay_after_the_subscription_comes_back_resyncs_what_the_history_lost() {
    let fixture = Fixture::new().await;
    fixture.history.append(fixture.alice, "e0");
    let (mut client, _session) = connect(&fixture, ALICE, None).await;
    silent(&mut client).await;
    for n in 1..10 {
        fixture.history.append(fixture.alice, &format!("e{n}"));
    }
    fixture.history.trim(fixture.alice, 3);

    fixture.publish(FeedEvent::Subscribed).await;

    resync(&mut client).await;
    let next = appended(&fixture, fixture.alice, "e10").await;
    assert_eq!(next_event(&mut client).await, next.to_string());
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_connection_replaying_when_the_node_subscribes_again_goes_on_from_where_it_was() {
    let fixture = Fixture::new().await;
    let history: Vec<EventId> = (0..150)
        .map(|n| fixture.history.append(fixture.alice, &format!("e{n}")))
        .collect();
    let (mut client, _session) = connect(&fixture, ALICE, Some(&history[0].to_string())).await;
    assert_eq!(next_events(&mut client, 10).await, ids(&history[1..11]));

    fixture.publish(FeedEvent::Subscribed).await;

    assert_eq!(next_events(&mut client, 139).await, ids(&history[11..]));
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn an_event_too_large_to_send_is_dropped_and_the_next_one_comes() {
    let fixture = Fixture::new().await;
    let (mut client, _session) = connect(&fixture, ALICE, None).await;
    let huge = json!({ "padding": "x".repeat(32 * 1024) });
    let dropped = fixture.history.append_with(fixture.alice, "huge", huge);
    fixture
        .publish(FeedEvent::UserEvent {
            user: fixture.alice,
            id: dropped,
        })
        .await;

    let next = appended(&fixture, fixture.alice, "e1").await;

    assert_eq!(next_event(&mut client).await, next.to_string());
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_replay_in_flight_when_the_node_subscribes_again_is_followed_by_what_it_missed() {
    let fixture = Fixture::new().await;
    let first = fixture.history.append(fixture.alice, "e0");
    let second = fixture.history.append(fixture.alice, "e1");
    fixture.history.hold();
    let (mut client, _session) = connect(&fixture, ALICE, Some(&first.to_string())).await;
    fixture.history.replays_asked(1).await;
    // Published while the node's subscription was down: no notification reached it.
    let missed = fixture.history.append(fixture.alice, "e2");

    fixture.publish(FeedEvent::Subscribed).await;
    fixture.history.release();
    fixture.history.release();

    assert_eq!(next_events(&mut client, 2).await, ids(&[second, missed]));
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_baseline_read_in_flight_when_the_node_subscribes_again_is_followed_by_what_it_missed() {
    let fixture = Fixture::new().await;
    fixture.history.append(fixture.alice, "e0");
    fixture.history.hold();
    let (mut client, _session) = start_session(&fixture, Admission::Open);
    client.send_json(json!({ "type": "auth", "token": ALICE }));
    fixture.history.calls_made(1).await;
    let missed = fixture.history.append(fixture.alice, "e1");

    fixture.publish(FeedEvent::Subscribed).await;
    fixture.history.release();
    fixture.history.release();

    assert_eq!(client.next_json().await["type"], "ready");
    assert_eq!(next_event(&mut client).await, missed.to_string());
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn ready_comes_once_the_connection_has_joined_and_its_baseline_is_read() {
    let fixture = Fixture::new().await;
    fixture.history.append(fixture.alice, "e0");
    fixture.history.hold();
    let (mut client, _session) = start_session(&fixture, Admission::Open);
    client.send_json(json!({ "type": "auth", "token": ALICE }));
    fixture.history.calls_made(1).await;

    silent(&mut client).await;
    // Appended once the baseline was read, so after it: an app that refetches on `ready` gets
    // it from its refetch or from the socket, never from neither.
    let appended_after = appended(&fixture, fixture.alice, "e1").await;
    fixture.history.release();
    fixture.history.release();

    assert_eq!(client.next_json().await["type"], "ready");
    assert_eq!(next_event(&mut client).await, appended_after.to_string());
    silent(&mut client).await;
}

#[tokio::test(start_paused = true)]
async fn a_resumed_connection_gets_ready_at_once_and_its_replay_after() {
    let fixture = Fixture::new().await;
    let first = fixture.history.append(fixture.alice, "e0");
    let second = fixture.history.append(fixture.alice, "e1");
    fixture.history.hold();

    let (mut client, _session) = connect(&fixture, ALICE, Some(&first.to_string())).await;

    fixture.history.release();
    assert_eq!(next_event(&mut client).await, second.to_string());
}

#[tokio::test(start_paused = true)]
async fn a_baseline_unread_by_the_handshakes_deadline_closes_with_1013() {
    let fixture = Fixture::new().await;
    fixture.history.fail(true);
    let (mut client, session) = start_session(&fixture, Admission::Open);
    let start = tokio::time::Instant::now();

    client.send_json(json!({ "type": "auth", "token": ALICE }));

    let (code, _) = client.next_close().await;
    assert_eq!(code, 1013);
    assert_eq!(start.elapsed(), crate::session::Timings::SPEC.handshake);
    client.answer_close();
    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(crate::close::CloseReason::TryAgainLater)
    );
}

#[tokio::test(start_paused = true)]
async fn a_ninth_connection_of_one_user_on_the_node_is_refused_with_1008() {
    let fixture = Fixture::new().await;
    let mut alices = Vec::new();
    for _ in 0..8 {
        alices.push(connect(&fixture, ALICE, None).await);
    }
    let (mut ninth, session) = start_session(&fixture, Admission::Open);

    ninth.send_json(json!({ "type": "auth", "token": ALICE }));

    let (code, reason) = ninth.next_close().await;
    assert_eq!(code, 1008);
    assert_eq!(
        reason,
        crate::close::CloseReason::TooManyConnections.meaning()
    );
    ninth.answer_close();
    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(crate::close::CloseReason::TooManyConnections)
    );
    let _bob = connect(&fixture, BOB, None).await;
    let (mut first, first_session) = alices.remove(0);
    first.hang_up();
    first_session.await.unwrap();
    let _again = connect(&fixture, ALICE, None).await;
}

#[tokio::test(start_paused = true)]
async fn a_connection_dropped_for_falling_behind_counts_against_its_users_cap_until_its_session_ends()
 {
    let limits = Limits {
        per_user: 2,
        ..Limits::SPEC
    };
    let fixture = Fixture::with_limits(Timings::SPEC, limits).await;
    let (stuck, stuck_session) = connect(&fixture, ALICE, None).await;
    stuck.stall();
    // Its session waits on this event's send, up to a minute, as behind a client that reads
    // nothing.
    appended(&fixture, fixture.alice, "e0").await;
    tokio::time::sleep(QUIET).await;
    let history: Vec<EventId> = (1..300)
        .map(|n| fixture.history.append(fixture.alice, &format!("e{n}")))
        .collect();
    // The hub drops the stuck connection once its queue is full.
    fixture
        .publish(FeedEvent::UserEvent {
            user: fixture.alice,
            id: history[298],
        })
        .await;
    tokio::time::sleep(QUIET).await;
    let (phone, _phone_session) = connect(&fixture, ALICE, None).await;
    let (mut third, third_session) = start_session(&fixture, Admission::Open);

    third.send_json(json!({ "type": "auth", "token": ALICE }));

    assert_eq!(third.next_close().await.0, 1008);
    third.answer_close();
    third_session.await.unwrap();
    // Heard from, so that its session outlives the stuck one.
    tokio::time::sleep(Duration::from_secs(30)).await;
    phone.send(Message::Pong(Bytes::new()));
    assert_eq!(stuck_session.await.unwrap(), Ending::Lost);
    let _again = connect(&fixture, ALICE, None).await;
    let (mut over, _over_session) = start_session(&fixture, Admission::Open);
    over.send_json(json!({ "type": "auth", "token": ALICE }));
    assert_eq!(over.next_close().await.0, 1008);
}

#[tokio::test(start_paused = true)]
async fn the_hubs_read_apart_within_a_second_once_the_node_subscribes_again() {
    let fixture = Fixture::new().await;
    let (mut alice, _alice_session) = connect(&fixture, ALICE, None).await;
    let (mut bob, _bob_session) = connect(&fixture, BOB, None).await;
    let alices = fixture.history.append(fixture.alice, "a0");
    let bobs = fixture.history.append(fixture.bob, "b0");
    let subscribed_at = tokio::time::Instant::now();

    fixture.publish(FeedEvent::Subscribed).await;

    assert_eq!(next_event(&mut alice).await, alices.to_string());
    assert_eq!(next_event(&mut bob).await, bobs.to_string());
    let first_reads: Vec<tokio::time::Instant> = [fixture.alice, fixture.bob]
        .into_iter()
        .map(|user| fixture.history.replay_times(user)[0])
        .collect();
    for read in &first_reads {
        assert!(
            *read - subscribed_at <= Duration::from_secs(1),
            "{first_reads:?}"
        );
    }
    assert_ne!(first_reads[0], first_reads[1]);
}

#[tokio::test(start_paused = true)]
async fn an_event_of_a_type_the_gateway_sends_itself_is_dropped_and_the_next_one_comes() {
    for kind in crate::RESERVED_EVENT_TYPES {
        let fixture = Fixture::new().await;
        let (mut client, _session) = connect(&fixture, ALICE, None).await;
        appended(&fixture, fixture.alice, kind).await;

        let next = appended(&fixture, fixture.alice, "plan.changed").await;

        assert_eq!(next_event(&mut client).await, next.to_string(), "{kind}");
        silent(&mut client).await;
    }
}
