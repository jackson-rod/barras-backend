//! What a connection follows of the node's latest values (spec §6.5): an instrument's slot on
//! `market:{symbol}`, or the trends' slot. A connection sends from a slot at most once per its
//! spacing, a second for ticks, and always the newest value: the values that came meanwhile are
//! superseded, and a slow connection only skips values. A follow is woken by its slot only when
//! it may send, so a slot that changes ten times a second wakes it once.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::time::Instant;

use crate::market::{Frame, Slot};

/// Waits for the slot's next value, and hands the slot back; `None` once the slot is gone.
type Changed = Pin<Box<dyn Future<Output = Option<Slot>> + Send>>;

/// A slot a connection follows, and when it may next send from it.
pub(crate) struct Follow {
    stage: Stage,
    /// The least time between two values sent from the slot.
    spacing: Duration,
    /// The place of the last value the connection was sent from the slot, or of the value the
    /// slot held when the connection began to follow it: the places between it and the next
    /// value sent are the values superseded.
    seq: u64,
}

enum Stage {
    /// Waiting for the slot's next value.
    Waiting(Changed),
    /// The slot has a value the connection has not been sent, which goes out at once.
    Due(Slot),
    /// A value went out, or the connection began to follow, at `until` less the spacing: the
    /// slot is looked at again at `until`.
    Resting { slot: Slot, until: Instant },
    /// The slot is gone, which the node never does to a slot it keeps.
    Gone,
}

/// A value to send from a slot, and how many values of the slot it superseded since the last
/// the connection was sent.
#[derive(Debug)]
pub(crate) struct Outgoing {
    pub(crate) frame: Arc<Frame>,
    pub(crate) superseded: u64,
}

impl Follow {
    /// Follows `slot`, sending from it at most once per `spacing`. The slot's value now, which
    /// the connection is sent first, is returned: the follow then rests for `spacing`, as after
    /// any value sent, even when the first value came from elsewhere.
    pub(crate) fn begin(mut slot: Slot, spacing: Duration) -> (Self, Option<Arc<Frame>>) {
        let current = slot.borrow_and_update().clone();
        let seq = current.as_ref().map_or(0, |frame| frame.seq);
        let follow = Self {
            stage: rest(slot, spacing),
            spacing,
            seq,
        };
        (follow, current)
    }

    /// Ready once the slot has a value that may go out now; [`take`](Self::take) then takes it.
    pub(crate) fn poll_changed(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        let Stage::Waiting(changed) = &mut self.stage else {
            return Poll::Pending;
        };
        let Poll::Ready(slot) = changed.as_mut().poll(cx) else {
            return Poll::Pending;
        };
        match slot {
            Some(slot) => {
                self.stage = Stage::Due(slot);
                Poll::Ready(())
            }
            None => {
                self.stage = Stage::Gone;
                Poll::Pending
            }
        }
    }

    /// When the follow has something to do on its own: at once with a value due, at the end of
    /// its rest, or never while it waits for its slot.
    pub(crate) fn wakes_at(&self, now: Instant) -> Option<Instant> {
        match &self.stage {
            Stage::Due(_) => Some(now),
            Stage::Resting { until, .. } => Some(*until),
            Stage::Waiting(_) | Stage::Gone => None,
        }
    }

    /// The value to send now, if any: the slot's newest, once the follow may send. A follow
    /// whose rest is over and whose slot has no new value waits for its next one.
    pub(crate) fn take(&mut self, now: Instant) -> Option<Outgoing> {
        let mut slot = match std::mem::replace(&mut self.stage, Stage::Gone) {
            Stage::Due(slot) => slot,
            Stage::Resting { slot, until }
                if now >= until && slot.has_changed().unwrap_or(false) =>
            {
                slot
            }
            // Not marked seen: a value that comes from now on wakes the wait.
            Stage::Resting { slot, until } if now >= until => {
                self.stage = Stage::Waiting(wait(slot));
                return None;
            }
            stage => {
                self.stage = stage;
                return None;
            }
        };
        let newest = slot.borrow_and_update().clone();
        let Some(frame) = newest else {
            self.stage = Stage::Waiting(wait(slot));
            return None;
        };
        let superseded = frame.seq.saturating_sub(self.seq).saturating_sub(1);
        self.seq = frame.seq;
        self.stage = rest(slot, self.spacing);
        Some(Outgoing { frame, superseded })
    }
}

/// The stage after a value went out: a rest for `spacing`, or straight back to waiting when
/// there is none.
fn rest(slot: Slot, spacing: Duration) -> Stage {
    if spacing.is_zero() {
        Stage::Waiting(wait(slot))
    } else {
        Stage::Resting {
            slot,
            until: Instant::now() + spacing,
        }
    }
}

fn wait(mut slot: Slot) -> Changed {
    Box::pin(async move { slot.changed().await.ok().map(|()| slot) })
}

#[cfg(test)]
mod tests {
    use std::future::poll_fn;

    use axum::extract::ws::Utf8Bytes;
    use tokio::sync::watch;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// A slot the test writes, as the node's market does.
    struct Source(watch::Sender<Option<Arc<Frame>>>);

    impl Source {
        fn new() -> Self {
            Self(watch::Sender::new(None))
        }

        fn slot(&self) -> Slot {
            self.0.subscribe()
        }

        /// Stores the slot's next value, whose text is `text`.
        fn publish(&self, text: &str) {
            self.0.send_modify(|value| {
                let seq = value.as_ref().map_or(0, |frame| frame.seq) + 1;
                *value = Some(Arc::new(Frame {
                    seq,
                    text: Utf8Bytes::from(text),
                    at: time::OffsetDateTime::UNIX_EPOCH,
                }));
            });
        }
    }

    /// Waits until the follow has a value, or the deadline of its rest comes, and takes what is
    /// due: what a session's loop does with it.
    async fn next(follow: &mut Follow) -> Option<(String, u64)> {
        loop {
            let now = Instant::now();
            if let Some(send) = follow.take(now) {
                return Some((send.frame.text.as_str().to_owned(), send.superseded));
            }
            match follow.wakes_at(now) {
                Some(at) => tokio::time::sleep_until(at).await,
                None => poll_fn(|cx| follow.poll_changed(cx)).await,
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_value_is_the_slots_value_now_and_the_next_waits_a_second() {
        let source = Source::new();
        source.publish("first");
        let (mut follow, current) = Follow::begin(source.slot(), SECOND);
        let start = Instant::now();

        source.publish("second");

        assert_eq!(current.unwrap().text.as_str(), "first");
        assert_eq!(next(&mut follow).await, Some(("second".to_owned(), 0)));
        assert_eq!(start.elapsed(), SECOND);
    }

    #[tokio::test(start_paused = true)]
    async fn a_slot_with_no_value_yet_gives_none_first() {
        let source = Source::new();

        let (_follow, current) = Follow::begin(source.slot(), SECOND);

        assert!(current.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_value_after_a_quiet_second_goes_out_at_once() {
        let source = Source::new();
        let (mut follow, _) = Follow::begin(source.slot(), SECOND);
        tokio::time::sleep(SECOND * 3).await;
        let start = Instant::now();

        source.publish("late");

        assert_eq!(next(&mut follow).await, Some(("late".to_owned(), 0)));
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn values_within_a_second_go_out_once_as_the_newest_counting_the_superseded() {
        let source = Source::new();
        let (mut follow, _) = Follow::begin(source.slot(), SECOND);
        tokio::time::sleep(SECOND * 2).await;
        source.publish("1");
        assert_eq!(next(&mut follow).await, Some(("1".to_owned(), 0)));
        let sent_at = Instant::now();

        for value in ["2", "3", "4", "5"] {
            tokio::time::sleep(Duration::from_millis(100)).await;
            source.publish(value);
        }

        assert_eq!(next(&mut follow).await, Some(("5".to_owned(), 3)));
        assert_eq!(sent_at.elapsed(), SECOND);
    }

    #[tokio::test(start_paused = true)]
    async fn a_steady_stream_goes_out_once_a_second() {
        let source = Source::new();
        let (mut follow, _) = Follow::begin(source.slot(), SECOND);
        // Off the whole seconds, so that no value and no end of a rest come at one instant.
        let publishing = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            for n in 1..=50 {
                source.publish(&n.to_string());
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        let start = Instant::now();

        let mut sent = Vec::new();
        while sent.len() < 4 {
            let (value, _) = next(&mut follow).await.unwrap();
            sent.push((value, start.elapsed()));
        }

        let times: Vec<Duration> = sent.iter().map(|(_, at)| *at).collect();
        assert_eq!(times, [SECOND, SECOND * 2, SECOND * 3, SECOND * 4]);
        let values: Vec<&str> = sent.iter().map(|(value, _)| value.as_str()).collect();
        assert_eq!(values, ["10", "20", "30", "40"]);
        drop(publishing);
    }

    #[tokio::test(start_paused = true)]
    async fn a_rest_that_ends_with_no_new_value_waits_for_the_next() {
        let source = Source::new();
        source.publish("first");
        let (mut follow, _) = Follow::begin(source.slot(), SECOND);

        tokio::time::sleep(SECOND).await;

        assert!(follow.take(Instant::now()).is_none());
        assert_eq!(follow.wakes_at(Instant::now()), None);
        source.publish("second");
        assert_eq!(next(&mut follow).await, Some(("second".to_owned(), 0)));
    }

    #[tokio::test(start_paused = true)]
    async fn without_spacing_each_value_goes_out_as_soon_as_it_is_taken() {
        let source = Source::new();
        let (mut follow, _) = Follow::begin(source.slot(), Duration::ZERO);
        let start = Instant::now();

        source.publish("1");
        assert_eq!(next(&mut follow).await, Some(("1".to_owned(), 0)));
        source.publish("2");
        source.publish("3");

        assert_eq!(next(&mut follow).await, Some(("3".to_owned(), 1)));
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn the_values_before_the_follow_began_are_not_counted_as_superseded() {
        let source = Source::new();
        for value in ["1", "2", "3"] {
            source.publish(value);
        }
        let (mut follow, current) = Follow::begin(source.slot(), SECOND);

        source.publish("4");

        assert_eq!(current.unwrap().seq, 3);
        assert_eq!(next(&mut follow).await, Some(("4".to_owned(), 0)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_slot_that_is_gone_sends_nothing_more() {
        let source = Source::new();
        let (mut follow, _) = Follow::begin(source.slot(), Duration::ZERO);

        drop(source);

        let changed = poll_fn(|cx| Poll::Ready(follow.poll_changed(cx))).await;
        assert!(changed.is_pending());
        assert_eq!(follow.wakes_at(Instant::now()), None);
        assert!(follow.take(Instant::now()).is_none());
    }
}
