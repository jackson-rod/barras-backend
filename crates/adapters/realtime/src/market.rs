//! The node's latest values (spec §6.5): one slot per instrument, which holds its newest tick,
//! and one for the trends. The node's one subscription writes them, and each connection reads
//! the slots it follows, so that a slow connection only skips values and never holds the node.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::ws::Utf8Bytes;
use time::OffsetDateTime;
use tokio::sync::watch;

use crate::channels::Symbol;
use crate::events::{TickEvent, TrendEvent, written};
use crate::ports::{Tick, Trend};

/// A slot as a connection reads it: empty until its first value.
pub(crate) type Slot = watch::Receiver<Option<Arc<Frame>>>;

/// A value of a slot, as every connection that follows the slot sends it: the event's text,
/// written once for them all, its time, and the value's place among the slot's values.
#[derive(Debug)]
pub(crate) struct Frame {
    /// 1 for the slot's first value, and one more for each after it, so that a connection tells
    /// how many values were superseded before it was sent one.
    pub(crate) seq: u64,
    pub(crate) text: Utf8Bytes,
    /// When the value was made: a subscriber is sent the latest quote instead, when it is newer.
    pub(crate) at: OffsetDateTime,
}

/// The node's slots.
pub(crate) struct Market {
    /// Each instrument's slot, from its first tick or from the first connection that follows it,
    /// whichever comes first.
    instruments: Mutex<HashMap<Symbol, watch::Sender<Option<Arc<Frame>>>>>,
    trends: watch::Sender<Option<Arc<Frame>>>,
}

impl Market {
    pub(crate) fn new() -> Self {
        Self {
            instruments: Mutex::new(HashMap::new()),
            trends: watch::Sender::new(None),
        }
    }

    /// Makes `tick` its instrument's newest value. A tick whose symbol no channel can name, or
    /// whose event cannot be written, is logged and dropped.
    pub(crate) fn publish_tick(&self, tick: &Tick) {
        let Some(symbol) = Symbol::parse(&tick.symbol) else {
            tracing::warn!("a tick whose symbol no market channel can name was dropped");
            return;
        };
        let Some(text) = written(TickEvent::of(tick)) else {
            return;
        };
        let mut instruments = self.lock();
        let slot = instruments
            .entry(symbol)
            .or_insert_with(|| watch::Sender::new(None));
        store(slot, text, tick.at);
    }

    /// Makes `trend` the trends' newest value. One whose event cannot be written is logged and
    /// dropped.
    pub(crate) fn publish_trend(&self, trend: &Trend) {
        if let Some(text) = written(TrendEvent::of(trend)) {
            store(&self.trends, text, trend.at);
        }
    }

    /// The slot of the instrument `symbol`, made empty when the node has seen no tick of it yet.
    pub(crate) fn instrument(&self, symbol: &Symbol) -> Slot {
        self.lock()
            .entry(symbol.clone())
            .or_insert_with(|| watch::Sender::new(None))
            .subscribe()
    }

    /// The trends' slot.
    pub(crate) fn trends(&self) -> Slot {
        self.trends.subscribe()
    }

    /// The instruments' slots. A panic while they were held left each slot whole, since a slot
    /// changes in one step, so a poisoned lock is taken as it is.
    fn lock(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<Symbol, watch::Sender<Option<Arc<Frame>>>>> {
        self.instruments
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Makes `text`, made `at`, the newest value of `slot`, one place after the value it replaces.
fn store(slot: &watch::Sender<Option<Arc<Frame>>>, text: Utf8Bytes, at: OffsetDateTime) {
    slot.send_modify(|value| {
        let seq = value.as_ref().map_or(0, |frame| frame.seq) + 1;
        *value = Some(Arc::new(Frame { seq, text, at }));
    });
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + seconds).unwrap()
    }

    fn tick(symbol: &str, price: &str) -> Tick {
        Tick {
            symbol: symbol.to_owned(),
            at: at(0),
            data: json!({ "price": price }),
        }
    }

    fn symbol(text: &str) -> Symbol {
        Symbol::parse(text).unwrap()
    }

    /// The slot's value now: its place and its frame, parsed.
    fn value(slot: &Slot) -> Option<(u64, Value)> {
        slot.borrow().as_ref().map(|frame| {
            let parsed = serde_json::from_str(frame.text.as_str()).unwrap();
            (frame.seq, parsed)
        })
    }

    #[test]
    fn a_tick_becomes_its_instruments_newest_value_written_as_a_tick_event() {
        let market = Market::new();
        let slot = market.instrument(&symbol("BTC-COP"));

        market.publish_tick(&tick("BTC-COP", "412000000.00"));

        let (seq, frame) = value(&slot).unwrap();
        assert_eq!(seq, 1);
        assert_eq!(frame["type"], "tick");
        assert_eq!(
            frame["data"],
            json!({ "symbol": "BTC-COP", "quote": { "price": "412000000.00" } })
        );
    }

    #[test]
    fn each_tick_takes_the_next_place_and_replaces_the_one_before() {
        let market = Market::new();
        market.publish_tick(&tick("BTC-COP", "1"));
        market.publish_tick(&tick("BTC-COP", "2"));

        let slot = market.instrument(&symbol("BTC-COP"));
        market.publish_tick(&tick("BTC-COP", "3"));

        let (seq, frame) = value(&slot).unwrap();
        assert_eq!(seq, 3);
        assert_eq!(frame["data"]["quote"]["price"], "3");
    }

    #[test]
    fn each_instrument_has_its_own_slot() {
        let market = Market::new();
        let bitcoin = market.instrument(&symbol("BTC-COP"));
        let ecopetrol = market.instrument(&symbol("ECOPETROL"));

        market.publish_tick(&tick("ECOPETROL", "2400"));

        assert_eq!(value(&bitcoin), None);
        assert_eq!(value(&ecopetrol).unwrap().0, 1);
    }

    #[test]
    fn a_slot_followed_before_its_first_tick_gets_it() {
        let market = Market::new();
        let mut slot = market.instrument(&symbol("BTC-COP"));
        assert!(!slot.has_changed().unwrap());

        market.publish_tick(&tick("BTC-COP", "1"));

        assert!(slot.has_changed().unwrap());
        assert_eq!(slot.borrow_and_update().as_ref().unwrap().seq, 1);
    }

    #[test]
    fn a_tick_whose_symbol_no_channel_can_name_is_dropped() {
        let market = Market::new();

        market.publish_tick(&tick("btc cop", "1"));

        assert!(market.lock().is_empty());
    }

    #[test]
    fn a_tick_whose_event_cannot_be_written_leaves_the_slot_as_it_was() {
        let market = Market::new();
        market.publish_tick(&tick("BTC-COP", "1"));
        let before_year_zero = Tick {
            at: OffsetDateTime::from_unix_timestamp(-62_200_000_000).unwrap(),
            ..tick("BTC-COP", "2")
        };

        market.publish_tick(&before_year_zero);

        let slot = market.instrument(&symbol("BTC-COP"));
        assert_eq!(value(&slot).unwrap().1["data"]["quote"]["price"], "1");
    }

    #[test]
    fn a_tick_whose_frame_is_over_32_kib_is_dropped_and_the_slot_stays_as_it_was() {
        let market = Market::new();
        market.publish_tick(&tick("BTC-COP", "1"));
        let huge = Tick {
            data: json!({ "price": "2", "padding": "x".repeat(32 * 1024) }),
            ..tick("BTC-COP", "2")
        };

        market.publish_tick(&huge);

        let slot = market.instrument(&symbol("BTC-COP"));
        assert_eq!(value(&slot).unwrap().1["data"]["quote"]["price"], "1");
    }

    #[test]
    fn a_trend_becomes_the_trends_newest_value() {
        let market = Market::new();
        let slot = market.trends();
        assert_eq!(value(&slot), None);

        for score in [91, 93] {
            market.publish_trend(&Trend {
                at: at(1),
                data: json!({ "items": [{ "symbol": "BTC-USD", "score": score }] }),
            });
        }

        let (seq, frame) = value(&slot).unwrap();
        assert_eq!(seq, 2);
        assert_eq!(frame["type"], "trend");
        assert_eq!(frame["data"]["items"][0]["score"], 93);
    }
}
