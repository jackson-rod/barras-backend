//! `Throttle`: at most one quote of an instrument every 250 ms, the newest (BAR-34 plan R11, S2).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use barras_kernel::InstrumentId;

use super::market_quote::MarketQuote;

/// The quotes that wait for their instrument's window to end. It reads no clock: the feed's loop
/// hands it the instants.
#[derive(Debug, Default)]
pub struct Throttle {
    instruments: HashMap<InstrumentId, Window>,
}

/// An instrument's window: when it ends, and the newest quote offered in it.
#[derive(Debug, Clone, Copy)]
struct Window {
    ends_at: Instant,
    waiting: Option<MarketQuote>,
}

/// When an offered quote goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    Now,
    /// It waits, unless a newer one takes its place, for `Throttle::take_due` at this instant.
    At(Instant),
}

impl Throttle {
    /// How long an instrument waits between two quotes.
    pub const WINDOW: Duration = Duration::from_millis(250);

    /// Offers an instrument's newest quote, which takes the place of the one that waits.
    pub fn offer(&mut self, quote: MarketQuote, now: Instant) -> Release {
        if let Some(window) = self.instruments.get_mut(&quote.instrument)
            && now < window.ends_at
        {
            window.waiting = Some(quote);
            return Release::At(window.ends_at);
        }
        self.instruments.insert(quote.instrument, Window::from(now));
        Release::Now
    }

    /// When the next quote that waits is due; none when none waits.
    pub fn next_due(&self) -> Option<Instant> {
        self.instruments
            .values()
            .filter(|window| window.waiting.is_some())
            .map(|window| window.ends_at)
            .min()
    }

    /// Takes the quotes that are due, in no order. Each starts its instrument's next window now,
    /// not when it was due, so that a late loop never sends two too close.
    pub fn take_due(&mut self, now: Instant) -> Vec<MarketQuote> {
        self.instruments
            .values_mut()
            .filter(|window| window.ends_at <= now)
            .filter_map(|window| {
                let quote = window.waiting.take()?;
                *window = Window::from(now);
                Some(quote)
            })
            .collect()
    }
}

impl Window {
    /// The window that a quote sent now opens.
    fn from(now: Instant) -> Self {
        Self {
            ends_at: now + Throttle::WINDOW,
            waiting: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::domain::market_change::MarketChange;
    use crate::domain::market_number::{MarketNumber, MarketPrice};

    fn quote(instrument: InstrumentId, price: &str) -> MarketQuote {
        let zero = MarketNumber::parse("0").unwrap();
        MarketQuote {
            instrument,
            price: MarketPrice::parse(price).unwrap(),
            change_24h: MarketChange::new(0.into()).unwrap(),
            high_24h: zero,
            low_24h: zero,
            volume_24h: zero,
            quote_volume_24h: zero,
            at: datetime!(2026-12-21 15:00 UTC),
        }
    }

    /// The instants of a test, in milliseconds after its start.
    fn clock() -> impl Fn(u64) -> Instant {
        let start = Instant::now();
        move |milliseconds| start + Duration::from_millis(milliseconds)
    }

    #[test]
    fn a_change_after_250_quiet_milliseconds_goes_at_once() {
        let (id, at, mut throttle) = (InstrumentId::generate(), clock(), Throttle::default());
        assert_eq!(throttle.offer(quote(id, "1"), at(0)), Release::Now);
        assert_eq!(throttle.offer(quote(id, "2"), at(250)), Release::Now);
        assert_eq!(throttle.next_due(), None);
        assert_eq!(throttle.take_due(at(9_000)), []);
    }

    #[test]
    fn in_a_burst_only_the_newest_goes_at_the_end_of_its_window() {
        let (id, at, mut throttle) = (InstrumentId::generate(), clock(), Throttle::default());
        throttle.offer(quote(id, "1"), at(0));
        for (price, milliseconds) in [("2", 1), ("3", 249)] {
            let release = throttle.offer(quote(id, price), at(milliseconds));
            assert_eq!(release, Release::At(at(250)));
        }
        assert_eq!(throttle.next_due(), Some(at(250)));
        assert_eq!(throttle.take_due(at(249)), []);
        assert_eq!(throttle.take_due(at(250)), [quote(id, "3")]);
        assert_eq!(
            (throttle.next_due(), throttle.take_due(at(250))),
            (None, vec![])
        );
    }

    #[test]
    fn a_quote_taken_late_opens_its_window_when_it_goes() {
        let (id, at, mut throttle) = (InstrumentId::generate(), clock(), Throttle::default());
        throttle.offer(quote(id, "1"), at(0));
        throttle.offer(quote(id, "2"), at(10));
        assert_eq!(throttle.take_due(at(300)), [quote(id, "2")]);
        let release = throttle.offer(quote(id, "3"), at(549));
        assert_eq!(release, Release::At(at(550)));
    }

    #[test]
    fn a_quote_offered_once_the_window_ended_goes_in_place_of_the_one_that_waited() {
        let (id, at, mut throttle) = (InstrumentId::generate(), clock(), Throttle::default());
        throttle.offer(quote(id, "1"), at(0));
        throttle.offer(quote(id, "2"), at(10));
        assert_eq!(throttle.offer(quote(id, "3"), at(260)), Release::Now);
        assert_eq!(throttle.take_due(at(9_000)), []);
    }

    #[test]
    fn each_instrument_has_a_window_of_its_own_and_the_earliest_is_next() {
        let (at, mut throttle) = (clock(), Throttle::default());
        let [first, second] = [InstrumentId::generate(), InstrumentId::generate()];
        assert_eq!(throttle.offer(quote(first, "1"), at(0)), Release::Now);
        assert_eq!(throttle.offer(quote(second, "1"), at(100)), Release::Now);
        throttle.offer(quote(second, "2"), at(110));
        throttle.offer(quote(first, "2"), at(120));
        assert_eq!(throttle.next_due(), Some(at(250)));
        assert_eq!(throttle.take_due(at(250)), [quote(first, "2")]);
        assert_eq!(throttle.next_due(), Some(at(350)));
    }
}
