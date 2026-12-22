//! `WaitingQuotes`: what the book hands to the publisher and to the writer (BAR-34 plan S5).

use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

use barras_kernel::InstrumentId;
use barras_markets::domain::market_quote::MarketQuote;
use tokio::sync::Notify;

/// The newest quote of each instrument that waits, so that however slow its one taker is, it holds
/// no more than a quote per instrument, and handing one over never waits.
#[derive(Default)]
pub(super) struct WaitingQuotes {
    held: Mutex<Held>,
    came: Notify,
}

#[derive(Default)]
struct Held {
    quotes: HashMap<InstrumentId, MarketQuote>,
    /// The instruments in the order they began to wait, so that a busy one starves no other.
    order: VecDeque<InstrumentId>,
}

impl WaitingQuotes {
    /// Hands over an instrument's newest quote, which takes the place of the one that waits.
    pub(super) fn put(&self, quote: MarketQuote) {
        let mut held = self.held();
        if held.quotes.insert(quote.instrument, quote).is_none() {
            held.order.push_back(quote.instrument);
        }
        drop(held);
        self.came.notify_one();
    }

    /// Gives back quotes taken and not used, but for those of which a newer one came meanwhile.
    pub(super) fn put_back(&self, quotes: Vec<MarketQuote>) {
        let mut held = self.held();
        let Held {
            quotes: waiting,
            order,
        } = &mut *held;
        for quote in quotes {
            if let Entry::Vacant(free) = waiting.entry(quote.instrument) {
                free.insert(quote);
                order.push_back(quote.instrument);
            }
        }
    }

    /// The quote that began to wait first, once there is one. A call dropped before its answer takes
    /// none.
    pub(super) async fn next(&self) -> MarketQuote {
        loop {
            if let Some(quote) = self.pop() {
                return quote;
            }
            self.came.notified().await;
        }
    }

    /// Every quote that waits.
    pub(super) fn take_all(&self) -> Vec<MarketQuote> {
        std::iter::from_fn(|| self.pop()).collect()
    }

    fn pop(&self) -> Option<MarketQuote> {
        let mut held = self.held();
        let instrument = held.order.pop_front()?;
        held.quotes.remove(&instrument)
    }

    /// Never held across an await.
    fn held(&self) -> MutexGuard<'_, Held> {
        // Nothing panics while it is held.
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use barras_markets::testing::sample_quote;
    use time::OffsetDateTime;
    use time::macros::datetime;
    use tokio::time::timeout;

    use super::*;

    const AT: OffsetDateTime = datetime!(2026-12-21 15:00 UTC);

    #[tokio::test]
    async fn the_newest_quote_of_each_instrument_waits_in_the_order_they_came() {
        let (one, other) = (InstrumentId::generate(), InstrumentId::generate());
        let waiting = WaitingQuotes::default();
        waiting.put(sample_quote(one, 1, AT));
        waiting.put(sample_quote(other, 2, AT));
        waiting.put(sample_quote(one, 3, AT));

        assert_eq!(waiting.next().await, sample_quote(one, 3, AT));
        assert_eq!(waiting.next().await, sample_quote(other, 2, AT));
        assert!(waiting.take_all().is_empty());
    }

    #[tokio::test]
    async fn a_quote_given_back_waits_again_unless_a_newer_one_came() {
        let (one, other) = (InstrumentId::generate(), InstrumentId::generate());
        let waiting = WaitingQuotes::default();
        waiting.put(sample_quote(one, 1, AT));
        waiting.put(sample_quote(other, 2, AT));
        let taken = waiting.take_all();
        waiting.put(sample_quote(one, 3, AT));

        waiting.put_back(taken);

        assert_eq!(
            waiting.take_all(),
            [sample_quote(one, 3, AT), sample_quote(other, 2, AT)]
        );
    }

    #[tokio::test]
    async fn a_taker_that_waits_gets_the_quote_that_comes() {
        let one = InstrumentId::generate();
        let waiting = WaitingQuotes::default();

        let (taken, ()) = tokio::join!(
            timeout(std::time::Duration::from_secs(10), waiting.next()),
            async {
                tokio::task::yield_now().await;
                waiting.put(sample_quote(one, 1, AT));
            }
        );

        assert_eq!(taken.unwrap(), sample_quote(one, 1, AT));
    }
}
