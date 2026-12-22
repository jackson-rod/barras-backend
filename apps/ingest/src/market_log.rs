//! What the feed and the jobs of the market data log of the pairs they could not read: their symbols
//! and codes, never a price (BAR-34 plan S5, S17).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use barras_bootstrap::with_sources;
use barras_kernel::AppError;
use barras_markets::application::FailedPair;
use barras_markets::domain::symbol::Symbol;
use tokio::time::Instant;

/// The least time between two lines that say one symbol was left out of a reading.
const BETWEEN_LINES: Duration = Duration::from_secs(60);

/// The source has no such pair. A code of the log alone.
pub(crate) const PAIR_MISSING: &str = "MARKET_PAIR_MISSING";

/// The source gave a number outside the bounds of the market numbers, or a time that cannot be. A
/// code of the log alone.
pub(crate) const NUMBER_REFUSED: &str = "MARKET_NUMBER_REFUSED";

/// Something said at most once in a while.
pub(crate) struct AtMostEvery {
    period: Duration,
    last: Option<Instant>,
}

impl AtMostEvery {
    pub(crate) fn new(period: Duration) -> Self {
        Self { period, last: None }
    }

    /// Whether it may be said now, which then counts as said.
    pub(crate) fn allows(&mut self) -> bool {
        let allowed = self.last.is_none_or(|at| at.elapsed() >= self.period);
        if allowed {
            self.last = Some(Instant::now());
        }
        allowed
    }
}

/// The symbols a reading leaves out for one reason. Each is logged when it is first left out, and
/// again only once it came back: a reading made every 30 seconds would otherwise repeat a delisted
/// pair for ever. One that comes and goes, as a pair whose trades are refused now and then, is
/// logged at most once a minute.
pub(crate) struct LeftOut {
    reading: &'static str,
    code: &'static str,
    /// Those out, and said to be.
    symbols: HashSet<Symbol>,
    said: HashMap<Symbol, AtMostEvery>,
}

impl LeftOut {
    /// Nothing left out yet of `reading`, such as `ticker`; `code` is the reason.
    pub(crate) fn new(reading: &'static str, code: &'static str) -> Self {
        Self {
            reading,
            code,
            symbols: HashSet::new(),
            said: HashMap::new(),
        }
    }

    /// Takes a reading of every pair, which left out `symbols`. One that `failed`, whose request
    /// says nothing of the pair, is neither left out nor back.
    pub(crate) fn replace(&mut self, symbols: &[Symbol], failed: &[FailedPair]) {
        self.symbols.retain(|held| {
            symbols.contains(held) || failed.iter().any(|failure| failure.symbol == *held)
        });
        for symbol in symbols {
            self.add(symbol);
        }
    }

    /// Says that the symbol was left out.
    pub(crate) fn add(&mut self, symbol: &Symbol) {
        if self.symbols.contains(symbol) {
            return;
        }
        let said = self
            .said
            .entry(symbol.clone())
            .or_insert_with(|| AtMostEvery::new(BETWEEN_LINES));
        if said.allows() {
            self.symbols.insert(symbol.clone());
            tracing::warn!(
                symbol = symbol.as_str(),
                reading = self.reading,
                code = self.code,
                "a pair was left out"
            );
        }
    }

    /// Says that the symbol was read.
    pub(crate) fn remove(&mut self, symbol: &Symbol) {
        self.symbols.remove(symbol);
    }
}

/// Logs one line for the pairs whose bars could not be read or written, with the first of them: a
/// source that is down fails them all for one reason.
pub(crate) fn warn_failed(reading: &'static str, failed: &[FailedPair]) {
    if let Some(first) = failed.first() {
        tracing::warn!(
            reading,
            failed = failed.len(),
            symbol = first.symbol.as_str(),
            code = first.error.code(),
            error = %with_sources(&first.error),
            "bars could not be read or written"
        );
    }
}

#[cfg(test)]
mod tests {
    use barras_markets::domain::errors::MarketsError;
    use serde_json::Value;
    use tokio::time::advance;

    use super::*;
    use crate::tests::support::logged;

    fn symbol(text: &str) -> Symbol {
        Symbol::new(text).unwrap()
    }

    fn failure(text: &str) -> FailedPair {
        FailedPair {
            symbol: symbol(text),
            error: MarketsError::SourceFailed("the source is down".into()),
        }
    }

    /// The symbol of each line logged while `readings` ran, held to its code.
    async fn symbols_logged(readings: impl AsyncFnOnce(&mut LeftOut)) -> Vec<String> {
        let (_, _, lines) = logged(async {
            readings(&mut LeftOut::new("ticker", PAIR_MISSING)).await;
        })
        .await;
        lines
            .iter()
            .map(|line| {
                let fields = &line["fields"];
                assert_eq!(fields["message"], "a pair was left out", "{line}");
                assert_eq!(fields["reading"], "ticker", "{line}");
                assert_eq!(fields["code"], "MARKET_PAIR_MISSING", "{line}");
                fields["symbol"].as_str().unwrap().to_owned()
            })
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn a_symbol_left_out_is_logged_once_until_it_comes_back() {
        let logged = symbols_logged(async |left_out| {
            left_out.replace(&[symbol("ADA-USD")], &[]);
            left_out.replace(&[symbol("ADA-USD"), symbol("BTC-USD")], &[]);
            // ADA came back, then leaves again.
            left_out.replace(&[symbol("BTC-USD")], &[]);
            advance(BETWEEN_LINES).await;
            left_out.replace(&[symbol("ADA-USD"), symbol("BTC-USD")], &[]);
        })
        .await;

        assert_eq!(logged, ["ADA-USD", "BTC-USD", "ADA-USD"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_symbol_whose_request_failed_has_not_come_back() {
        let logged = symbols_logged(async |left_out| {
            left_out.replace(&[symbol("ADA-USD")], &[]);
            left_out.replace(&[], &[failure("ADA-USD")]);
            left_out.replace(&[symbol("ADA-USD")], &[]);
        })
        .await;

        assert_eq!(logged, ["ADA-USD"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_symbol_left_out_one_by_one_is_logged_once_until_it_is_read() {
        let logged = symbols_logged(async |left_out| {
            left_out.add(&symbol("ADA-USD"));
            left_out.add(&symbol("ADA-USD"));
            left_out.remove(&symbol("ADA-USD"));
            advance(BETWEEN_LINES).await;
            left_out.add(&symbol("ADA-USD"));
        })
        .await;

        assert_eq!(logged, ["ADA-USD", "ADA-USD"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_symbol_that_comes_and_goes_is_logged_once_a_minute_and_still_when_it_stays_out() {
        let logged = symbols_logged(async |left_out| {
            for _ in 0..100 {
                left_out.add(&symbol("ADA-USD"));
                left_out.remove(&symbol("ADA-USD"));
            }
            left_out.add(&symbol("BTC-USD"));
            // Out again within the minute, and still out after it.
            left_out.add(&symbol("ADA-USD"));
            advance(BETWEEN_LINES).await;
            left_out.add(&symbol("ADA-USD"));
            left_out.add(&symbol("ADA-USD"));
        })
        .await;

        assert_eq!(logged, ["ADA-USD", "BTC-USD", "ADA-USD"]);
    }

    #[tokio::test(start_paused = true)]
    async fn what_is_said_at_most_every_minute_is_said_again_at_the_minute() {
        let mut limit = AtMostEvery::new(BETWEEN_LINES);
        assert!(limit.allows());
        advance(BETWEEN_LINES - Duration::from_millis(1)).await;
        assert!(!limit.allows());
        // One refused does not count.
        advance(Duration::from_millis(1)).await;
        assert!(limit.allows());
        assert!(!limit.allows());
    }

    #[tokio::test]
    async fn the_pairs_that_failed_are_one_line_with_their_count_and_the_first_ones_code() {
        let (_, _, lines) = logged(async {
            warn_failed("minutes", &[]);
            warn_failed("minutes", &[failure("ADA-USD"), failure("BTC-USD")]);
        })
        .await;

        let [line] = lines.as_slice() else {
            panic!("not one line: {lines:?}");
        };
        let fields = &line["fields"];
        assert_eq!(line["level"], "WARN");
        assert_eq!(fields["failed"], 2);
        assert_eq!(fields["symbol"], "ADA-USD");
        assert_eq!(fields["code"], "MARKET_SOURCE_FAILED");
        assert_ne!(fields["error"], Value::Null);
    }
}
