//! `QuoteBook`: each instrument's quote between the events of a feed's run, from its trades and
//! the source's ticker (BAR-34 plan R2, R3, S2).

use std::collections::HashMap;

use barras_kernel::InstrumentId;
use thiserror::Error;
use time::{Duration, OffsetDateTime};

use super::extreme_price::ExtremePrice;
use super::market_change::MarketChange;
use super::market_number::{MarketNumber, MarketNumberError, MarketPrice};
use super::market_quote::MarketQuote;
use super::ticker_entry::TickerEntry;
use super::trade::Trade;

/// How far ahead of now the source may date an event: more than two clocks differ by.
const MOST_AHEAD: Duration = Duration::minutes(5);

/// How far behind now it may. A quiet pair's last trade can be hours old, or days; a week is how
/// long the latest quote is kept in Valkey, so an older one would say nothing.
const MOST_BEHIND: Duration = Duration::days(7);

/// Why the book refuses an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum QuoteRefused {
    /// A figure of the quote it makes is no market number.
    #[error(transparent)]
    Number(#[from] MarketNumberError),
    /// Its time cannot be. Kept, one far ahead would win over every true quote after it, here and in
    /// each store that keeps the newer of two.
    #[error("an event's time is at most 5 minutes ahead of now, and at most 7 days behind it")]
    Time,
}

/// The quotes of a run. Each event answers the quote when a figure other than its time changed,
/// and none when none did, or when no ticker has given the instrument its figures yet. An event
/// refused, for a number of its quote or for its time, leaves the instrument as it was.
#[derive(Debug, Default)]
pub struct QuoteBook {
    /// How many times the connection has changed, which names the current one.
    connection: u64,
    instruments: HashMap<InstrumentId, Held>,
}

/// What the book knows of an instrument.
#[derive(Debug, Clone)]
struct Held {
    day: Option<DayFigures>,
    trade: Option<LastTrade>,
    /// The trades that may still widen the high and the low of the ticker's next read, which can
    /// be older than they are.
    highest: ExtremePrice,
    lowest: ExtremePrice,
    /// The latest time the source gave. It never goes back, since the store keeps the newer of
    /// two quotes.
    at: OffsetDateTime,
    quote: Option<MarketQuote>,
}

/// What the ticker last said.
#[derive(Debug, Clone, Copy)]
struct DayFigures {
    last: MarketPrice,
    open: MarketPrice,
    high: MarketNumber,
    low: MarketNumber,
    volume: MarketNumber,
    quote_volume: MarketNumber,
    at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy)]
struct LastTrade {
    price: MarketPrice,
    at: OffsetDateTime,
    connection: u64,
}

impl QuoteBook {
    /// Says that the stream's connection opened or ended: the trades taken so far are no longer
    /// of the current one, so the ticker's next read that is not older than a pair's last trade gives
    /// the pair its price until it trades again.
    pub fn change_connection(&mut self) {
        self.connection += 1;
    }

    /// Takes a trade of the current connection, which comes at `now`.
    pub fn take_trade(
        &mut self,
        instrument: InstrumentId,
        trade: &Trade,
        now: OffsetDateTime,
    ) -> Result<Option<MarketQuote>, QuoteRefused> {
        let mut held = self.held(instrument, trade.at, now)?;
        held.trade = Some(LastTrade {
            price: trade.price,
            at: trade.at,
            connection: self.connection,
        });
        held.widen(trade);
        self.keep(instrument, held)
    }

    /// Takes the instrument's entry of a read of the ticker, which comes at `now`.
    pub fn take_ticker(
        &mut self,
        instrument: InstrumentId,
        entry: &TickerEntry,
        now: OffsetDateTime,
    ) -> Result<Option<MarketQuote>, QuoteRefused> {
        let mut held = self.held(instrument, entry.at, now)?;
        held.day = Some(DayFigures {
            last: entry.last,
            open: entry.open_24h,
            high: entry.high_24h,
            low: entry.low_24h,
            volume: entry.volume_24h,
            quote_volume: MarketQuote::quote_volume(entry.volume_24h, entry.vwap_24h)?,
            at: entry.at,
        });
        held.highest.forget_before(entry.at);
        held.lowest.forget_before(entry.at);
        self.keep(instrument, held)
    }

    /// A copy of what is held, for an event of `at` to change: it takes the place of the held one only
    /// when no number is refused.
    fn held(
        &self,
        instrument: InstrumentId,
        at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<Held, QuoteRefused> {
        if !(now - MOST_BEHIND..=now + MOST_AHEAD).contains(&at) {
            return Err(QuoteRefused::Time);
        }
        let mut held = self
            .instruments
            .get(&instrument)
            .cloned()
            .unwrap_or_else(|| Held::new(at));
        held.at = held.at.max(at);
        Ok(held)
    }

    fn keep(
        &mut self,
        instrument: InstrumentId,
        mut held: Held,
    ) -> Result<Option<MarketQuote>, QuoteRefused> {
        let before = held.quote;
        held.quote = held.quote_of(instrument, self.connection)?;
        let changed = held
            .quote
            .filter(|quote| !before.is_some_and(|before| before.has_the_figures_of(quote)));
        self.instruments.insert(instrument, held);
        Ok(changed)
    }
}

impl Held {
    fn new(at: OffsetDateTime) -> Self {
        Self {
            day: None,
            trade: None,
            highest: ExtremePrice::highest(),
            lowest: ExtremePrice::lowest(),
            at,
            quote: None,
        }
    }

    /// Keeps the trade if the ticker's read is not newer.
    fn widen(&mut self, trade: &Trade) {
        if self.day.is_some_and(|day| trade.at < day.at) {
            return;
        }
        self.highest.take(trade.price, trade.at);
        self.lowest.take(trade.price, trade.at);
    }

    /// The quote that the ticker's figures and the trades make, none before the first ticker.
    fn quote_of(
        &self,
        instrument: InstrumentId,
        connection: u64,
    ) -> Result<Option<MarketQuote>, MarketNumberError> {
        let Some(day) = self.day else {
            return Ok(None);
        };
        // The ticker's time is its answer's, not its last trade's, so only the connection tells
        // whether a trade may have been missed since the one held. A trade later than the answer is
        // newer than its price whatever the connection.
        let price = self
            .trade
            .filter(|trade| trade.connection == connection || trade.at > day.at)
            .map_or(day.last, |trade| trade.price);
        let (highest, lowest) = (self.highest.price(), self.lowest.price());
        Ok(Some(MarketQuote {
            instrument,
            price,
            change_24h: MarketChange::between(day.open, price)?,
            high_24h: highest.map_or(day.high, |price| day.high.max(price.into())),
            low_24h: lowest.map_or(day.low, |price| day.low.min(price.into())),
            volume_24h: day.volume,
            quote_volume_24h: day.quote_volume,
            at: self.at,
        }))
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;
    use time::macros::datetime;

    use super::*;
    use crate::domain::ticker_entry::TickerTexts;

    const TEXTS: TickerTexts<'static> = TickerTexts {
        last: "100",
        open_24h: "80",
        high_24h: "110",
        low_24h: "70",
        volume_24h: "10",
        vwap_24h: "90",
    };

    /// When every event comes, but those of a test of their times.
    const NOW: OffsetDateTime = datetime!(2026-12-21 15:01 UTC);

    /// The test's time, in seconds after an instant.
    fn at(seconds: i64) -> OffsetDateTime {
        datetime!(2026-12-21 15:00 UTC) + Duration::seconds(seconds)
    }

    fn trade(price: &str, seconds: i64) -> Trade {
        Trade::read("btcusd", price, "1", at(seconds)).unwrap()
    }

    fn entry(texts: TickerTexts<'_>, seconds: i64) -> TickerEntry {
        TickerEntry::read("btcusd", texts, at(seconds)).unwrap()
    }

    /// A book of one instrument, whose events answer the quote's price, high and low.
    struct Pair {
        book: QuoteBook,
        id: InstrumentId,
    }

    impl Pair {
        fn new() -> Self {
            Self {
                book: QuoteBook::default(),
                id: InstrumentId::generate(),
            }
        }

        fn with_ticker_at(seconds: i64) -> Self {
            let mut pair = Self::new();
            pair.ticker(TEXTS, seconds).unwrap();
            pair
        }

        fn trade(&mut self, price: &str, seconds: i64) -> Option<MarketQuote> {
            let trade = trade(price, seconds);
            self.book.take_trade(self.id, &trade, NOW).unwrap()
        }

        fn ticker(&mut self, texts: TickerTexts<'_>, seconds: i64) -> Option<MarketQuote> {
            let entry = entry(texts, seconds);
            self.book.take_ticker(self.id, &entry, NOW).unwrap()
        }
    }

    /// The quote's price, high and low.
    fn prices(quote: Option<MarketQuote>) -> Option<[String; 3]> {
        quote.map(|quote| {
            [quote.price.into(), quote.high_24h, quote.low_24h]
                .map(|number: MarketNumber| number.decimal().to_string())
        })
    }

    fn some(prices: [&str; 3]) -> Option<[String; 3]> {
        Some(prices.map(str::to_owned))
    }

    #[test]
    fn the_first_ticker_gives_a_quiet_pair_its_whole_quote() {
        let mut pair = Pair::new();
        let number = |text| MarketNumber::parse(text).unwrap();
        let quote = MarketQuote {
            instrument: pair.id,
            price: MarketPrice::parse("100").unwrap(),
            change_24h: MarketChange::new(25.into()).unwrap(),
            high_24h: number("110"),
            low_24h: number("70"),
            volume_24h: number("10"),
            quote_volume_24h: number("900"),
            at: at(0),
        };
        assert_eq!(pair.ticker(TEXTS, 0), Some(quote));
    }

    #[test]
    fn a_trade_moves_the_price_the_change_and_the_time() {
        let mut pair = Pair::with_ticker_at(0);
        let quote = pair.trade("90", 1).unwrap();
        assert_eq!(prices(Some(quote)), some(["90", "110", "70"]));
        assert_eq!(quote.change_24h.decimal().to_string(), "12.50");
        assert_eq!(quote.at, at(1));
    }

    #[test]
    fn an_event_that_moves_only_the_time_answers_nothing_and_the_next_carries_it() {
        let mut pair = Pair::with_ticker_at(0);
        assert_eq!(pair.trade("100", 5), None);
        assert_eq!(pair.ticker(TEXTS, 30), None);
        // The trade's time is older than the ticker's, and the quote's never goes back.
        let late = pair.trade("101", 20).unwrap();
        assert_eq!(late.at, at(30));
    }

    #[test]
    fn a_figure_of_24_hours_that_moves_alone_is_a_change() {
        let mut pair = Pair::with_ticker_at(0);
        let traded = TickerTexts {
            volume_24h: "11",
            ..TEXTS
        };
        let quote = pair.ticker(traded, 30).unwrap();
        assert_eq!(quote.volume_24h, MarketNumber::parse("11").unwrap());
        assert_eq!(quote.quote_volume_24h, MarketNumber::parse("990").unwrap());
    }

    #[test]
    fn a_trade_before_the_first_ticker_waits_for_it_and_gives_the_price() {
        let mut pair = Pair::new();
        assert_eq!(pair.trade("120", 3), None);
        let quote = pair.ticker(TEXTS, 1);
        assert_eq!(prices(quote), some(["120", "120", "70"]));
        assert_eq!(quote.map(|quote| quote.at), Some(at(3)));
    }

    #[test]
    fn the_ticker_never_gives_the_price_over_a_trade_of_the_same_connection() {
        let mut pair = Pair::with_ticker_at(0);
        pair.trade("95", 1);
        let later = TickerTexts {
            last: "99",
            ..TEXTS
        };
        assert_eq!(pair.ticker(later, 30), None);
    }

    #[test]
    fn after_a_connection_ends_the_ticker_gives_the_price_until_the_pair_trades_again() {
        let mut pair = Pair::with_ticker_at(0);
        pair.book.change_connection();
        pair.trade("95", 1);
        pair.book.change_connection();
        assert_eq!(prices(pair.ticker(TEXTS, 30)), some(["100", "110", "70"]));
        assert_eq!(prices(pair.trade("96", 31)), some(["96", "110", "70"]));
        assert_eq!(pair.ticker(TEXTS, 60), None);
    }

    #[test]
    fn the_trades_since_the_tickers_read_widen_its_high_and_its_low() {
        let mut pair = Pair::with_ticker_at(0);
        assert_eq!(prices(pair.trade("120", 1)), some(["120", "120", "70"]));
        assert_eq!(prices(pair.trade("60", 2)), some(["60", "120", "60"]));
        assert_eq!(prices(pair.trade("90", 3)), some(["90", "120", "60"]));
    }

    #[test]
    fn a_ticker_read_before_the_latest_trades_is_widened_by_them_alone() {
        let mut pair = Pair::with_ticker_at(0);
        for (price, seconds) in [("130", 1), ("60", 2), ("120", 10), ("65", 11), ("90", 12)] {
            pair.trade(price, seconds);
        }
        // Read at 10: the trades at 1 and 2 are the ticker's to tell, the one at 10 is not.
        assert_eq!(prices(pair.ticker(TEXTS, 10)), some(["90", "120", "65"]));
        assert_eq!(prices(pair.ticker(TEXTS, 12)), some(["90", "110", "70"]));
    }

    #[test]
    fn a_trade_that_arrives_late_never_hides_the_later_ones_from_the_ticker() {
        let mut pair = Pair::new();
        for (price, seconds) in [("95", 12), ("93", 13), ("130", 5), ("60", 6)] {
            pair.trade(price, seconds);
        }
        let narrow = TickerTexts {
            high_24h: "94",
            low_24h: "94",
            ..TEXTS
        };
        assert_eq!(prices(pair.ticker(narrow, 10)), some(["60", "95", "93"]));
    }

    #[test]
    fn a_trade_older_than_the_tickers_read_widens_nothing() {
        let mut pair = Pair::with_ticker_at(10);
        assert_eq!(prices(pair.trade("120", 9)), some(["120", "110", "70"]));
        assert_eq!(prices(pair.trade("60", 9)), some(["60", "110", "70"]));
        assert_eq!(prices(pair.trade("115", 10)), some(["115", "115", "70"]));
    }

    #[test]
    fn a_trade_of_a_connection_that_ended_gives_the_price_while_it_is_later_than_the_ticker() {
        let mut pair = Pair::with_ticker_at(0);
        pair.trade("95", 10);
        pair.book.change_connection();
        let busier = |volume_24h| TickerTexts {
            volume_24h,
            ..TEXTS
        };
        // Read before the trade, at its second, and after it.
        assert_eq!(
            prices(pair.ticker(busier("11"), 9)),
            some(["95", "110", "70"])
        );
        assert_eq!(
            prices(pair.ticker(busier("12"), 10)),
            some(["100", "110", "70"])
        );
        assert_eq!(pair.ticker(busier("12"), 11), None);
    }

    #[test]
    fn a_trade_at_the_second_of_the_tickers_read_still_widens_both() {
        let mut pair = Pair::with_ticker_at(0);
        pair.trade("120", 10);
        pair.trade("60", 10);
        assert_eq!(prices(pair.ticker(TEXTS, 9)), None);
        let traded = TickerTexts {
            volume_24h: "11",
            ..TEXTS
        };
        assert_eq!(prices(pair.ticker(traded, 10)), some(["60", "120", "60"]));
    }

    #[test]
    fn a_time_past_5_minutes_ahead_or_7_days_behind_is_refused_and_the_next_event_is_not() {
        let latest = NOW + Duration::minutes(5);
        let oldest = NOW - Duration::days(7);
        let second = Duration::SECOND;
        for (time, refused) in [
            (latest, false),
            (latest + second, true),
            (datetime!(9999-12-31 23:59:59 UTC), true),
            (oldest, false),
            (oldest - second, true),
            (OffsetDateTime::UNIX_EPOCH, true),
        ] {
            let trade = Trade::read("btcusd", "95", "1", time).unwrap();
            let entry = TickerEntry::read("btcusd", TEXTS, time).unwrap();
            let expected = refused.then_some(QuoteRefused::Time);

            let mut pair = Pair::new();
            let taken = pair.book.take_ticker(pair.id, &entry, NOW);
            assert_eq!(taken.err(), expected, "{time}");
            let taken = pair.book.take_trade(pair.id, &trade, NOW);
            assert_eq!(taken.err(), expected, "{time}");

            if refused {
                // It left nothing behind: a sane quote has its own time.
                let quote = pair.ticker(TEXTS, 0).unwrap();
                assert_eq!(quote.at, at(0), "{time}");
            }
        }
    }

    #[test]
    fn an_entry_whose_quote_volume_is_refused_leaves_the_quote_as_it_was() {
        let mut pair = Pair::with_ticker_at(0);
        let past = TickerTexts {
            last: "105",
            volume_24h: "999999999999999999",
            ..TEXTS
        };
        let refused = pair.book.take_ticker(pair.id, &entry(past, 30), NOW);
        assert_eq!(
            refused,
            Err(QuoteRefused::Number(MarketNumberError::OutOfBounds))
        );
        assert_eq!(pair.ticker(TEXTS, 0), None);
    }

    #[test]
    fn a_trade_whose_change_is_refused_leaves_the_quote_as_it_was() {
        let mut pair = Pair::new();
        let tiny_open = TickerTexts {
            last: "0.000000000000000001",
            open_24h: "0.000000000000000001",
            ..TEXTS
        };
        pair.ticker(tiny_open, 0);
        let refused = pair
            .book
            .take_trade(pair.id, &trade("999999999999999999", 1), NOW);
        assert_eq!(
            refused,
            Err(QuoteRefused::Number(MarketNumberError::OutOfBounds))
        );
        // Neither its price, nor its high, nor its time stayed.
        assert_eq!(pair.ticker(tiny_open, 0), None);
        let next = pair.trade("0.000000000000000002", 0).unwrap();
        assert_eq!(
            (next.at, next.high_24h),
            (at(0), MarketNumber::parse("110").unwrap())
        );
    }

    #[test]
    fn each_instrument_has_a_quote_of_its_own() {
        let mut pair = Pair::with_ticker_at(0);
        let other = InstrumentId::generate();
        assert_eq!(pair.book.take_trade(other, &trade("5", 1), NOW), Ok(None));
        let quote = pair.trade("101", 1).unwrap();
        assert_eq!(quote.instrument, pair.id);
    }
}
