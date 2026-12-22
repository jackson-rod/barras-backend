//! `Desk`: the task that holds the book. It works in memory alone, so no trade ever waits on a
//! publish, a write or a request (BAR-34 plan S5).

use std::collections::HashMap;
use std::sync::Arc;

use barras_kernel::Clock;
use barras_markets::application::ReadTickerOutput;
use barras_markets::domain::instrument::SourcedInstrument;
use barras_markets::domain::market_quote::MarketQuote;
use barras_markets::domain::quote_book::{QuoteBook, QuoteRefused};
use barras_markets::domain::symbol::Symbol;
use barras_markets::domain::throttle::{Release, Throttle};
use barras_markets::ports::StreamedTrade;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};
use tokio_util::sync::CancellationToken;

use super::waiting::WaitingQuotes;
use crate::market_log::{LeftOut, NUMBER_REFUSED, PAIR_MISSING};

/// What the stream's task tells the book. The changes of the connection come in the trades' own
/// channel, so that no trade passes for one of another connection.
pub(super) enum StreamEvent {
    /// A connection opened or ended.
    ConnectionChanged,
    Trade(StreamedTrade),
}

/// The quotes of a run, and those who take them.
pub(super) struct Desk {
    /// By the source's name of the pair.
    instruments: HashMap<String, SourcedInstrument>,
    book: QuoteBook,
    throttle: Throttle,
    /// By which the book judges the time of an event.
    clock: Arc<dyn Clock>,
    to_publish: Arc<WaitingQuotes>,
    to_write: Arc<WaitingQuotes>,
    missing: LeftOut,
    refused_entries: LeftOut,
    refused_trades: LeftOut,
}

impl Desk {
    pub(super) fn new(
        instruments: &[SourcedInstrument],
        clock: Arc<dyn Clock>,
        to_publish: Arc<WaitingQuotes>,
        to_write: Arc<WaitingQuotes>,
    ) -> Self {
        Self {
            instruments: instruments
                .iter()
                .map(|instrument| (instrument.pair.clone(), instrument.clone()))
                .collect(),
            book: QuoteBook::default(),
            throttle: Throttle::default(),
            clock,
            to_publish,
            to_write,
            missing: LeftOut::new("ticker", PAIR_MISSING),
            refused_entries: LeftOut::new("ticker", NUMBER_REFUSED),
            refused_trades: LeftOut::new("trades", NUMBER_REFUSED),
        }
    }

    /// Takes what comes until the run is cancelled, or a task that hands it something ends. Then it
    /// hands over the quotes that wait for their window, so that the last write holds them.
    pub(super) async fn run(
        mut self,
        mut stream: mpsc::Receiver<StreamEvent>,
        mut ticker: mpsc::Receiver<ReadTickerOutput>,
        cancel: CancellationToken,
    ) {
        loop {
            let due = self.throttle.next_due().map(Instant::from_std);
            tokio::select! {
                () = cancel.cancelled() => break,
                event = stream.recv() => match event {
                    Some(event) => self.take_event(event),
                    None => break,
                },
                read = ticker.recv() => match read {
                    Some(read) => self.take_ticker(read),
                    None => break,
                },
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    self.release(Instant::now());
                }
            }
        }
        // Every window is over by then.
        self.release(Instant::now() + Throttle::WINDOW);
    }

    /// Takes a read of the ticker, and logs the pairs it leaves out.
    pub(super) fn take_ticker(&mut self, read: ReadTickerOutput) {
        let now = self.clock.now();
        let mut refused = read.refused;
        for (_, entry) in read.entries {
            let Some(instrument) = self.instruments.get(&entry.pair) else {
                continue;
            };
            let symbol = instrument.symbol.clone();
            let taken = self.book.take_ticker(instrument.id, &entry, now);
            if self.offer(taken).is_err() {
                refused.push(symbol);
            }
        }
        self.missing.replace(&read.missing, &[]);
        self.refused_entries.replace(&refused, &[]);
    }

    fn take_event(&mut self, event: StreamEvent) {
        match event {
            StreamEvent::ConnectionChanged => self.book.change_connection(),
            StreamEvent::Trade(StreamedTrade::Refused { pair }) => {
                if let Some(symbol) = self.symbol_of(&pair) {
                    self.refused_trades.add(&symbol);
                }
            }
            StreamEvent::Trade(StreamedTrade::Trade(trade)) => {
                let Some(instrument) = self.instruments.get(&trade.pair) else {
                    return;
                };
                let symbol = instrument.symbol.clone();
                let taken = self
                    .book
                    .take_trade(instrument.id, &trade, self.clock.now());
                match self.offer(taken) {
                    Ok(()) => self.refused_trades.remove(&symbol),
                    Err(_) => self.refused_trades.add(&symbol),
                }
            }
        }
    }

    fn symbol_of(&self, pair: &str) -> Option<Symbol> {
        let instrument = self.instruments.get(pair)?;
        Some(instrument.symbol.clone())
    }

    /// Hands over the quote that changed, if one did, at once or at the end of its window.
    fn offer(
        &mut self,
        taken: Result<Option<MarketQuote>, QuoteRefused>,
    ) -> Result<(), QuoteRefused> {
        if let Some(quote) = taken?
            && self.throttle.offer(quote, Instant::now().into_std()) == Release::Now
        {
            self.hand_over(quote);
        }
        Ok(())
    }

    /// Hands over the quotes whose window is over at `now`.
    fn release(&mut self, now: Instant) {
        for quote in self.throttle.take_due(now.into_std()) {
            self.hand_over(quote);
        }
    }

    fn hand_over(&self, quote: MarketQuote) {
        self.to_publish.put(quote);
        self.to_write.put(quote);
    }
}
