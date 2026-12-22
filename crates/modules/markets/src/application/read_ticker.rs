//! `ReadTicker`: the listed instruments' figures of 24 hours, from the source's ticker (BAR-34
//! plan R2, S4).

use std::collections::HashMap;
use std::sync::Arc;

use barras_kernel::InstrumentId;

use crate::domain::errors::MarketsError;
use crate::domain::instrument::SourcedInstrument;
use crate::domain::symbol::Symbol;
use crate::domain::ticker_entry::TickerEntry;
use crate::ports::MarketSource;

/// Each instrument given is in one of the three.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadTickerOutput {
    pub entries: Vec<(InstrumentId, TickerEntry)>,
    /// The source has no such pair: `MARKET_PAIR_MISSING` in the log.
    pub missing: Vec<Symbol>,
    /// A number of the entry was refused: `MARKET_NUMBER_REFUSED` in the log.
    pub refused: Vec<Symbol>,
}

/// Reads the ticker once, and keeps the instruments' entries, in their order.
pub struct ReadTicker {
    pub source: Arc<dyn MarketSource>,
}

impl ReadTicker {
    pub async fn execute(
        &self,
        instruments: &[SourcedInstrument],
    ) -> Result<ReadTickerOutput, MarketsError> {
        let ticker = self.source.ticker().await?;
        let mut entries: HashMap<String, TickerEntry> = ticker
            .entries
            .into_iter()
            .map(|entry| (entry.pair.clone(), entry))
            .collect();
        let mut output = ReadTickerOutput::default();
        for instrument in instruments {
            if let Some(entry) = entries.remove(&instrument.pair) {
                output.entries.push((instrument.id, entry));
            } else if ticker.refused.contains(&instrument.pair) {
                output.refused.push(instrument.symbol.clone());
            } else {
                output.missing.push(instrument.symbol.clone());
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::domain::ticker_entry::TickerTexts;
    use crate::ports::SourceTicker;
    use crate::testing::{FakeSource, sample, sourced};

    fn entry(pair: &str) -> TickerEntry {
        let texts = TickerTexts {
            last: "5",
            open_24h: "4",
            high_24h: "6",
            low_24h: "3",
            volume_24h: "10",
            vwap_24h: "5",
        };
        TickerEntry::read(pair, texts, datetime!(2026-12-21 15:00 UTC)).unwrap()
    }

    #[tokio::test]
    async fn it_gives_each_instrument_its_entry_and_names_those_without_one() {
        let instruments = ["ADA-USD", "BTC-USD", "ETH-USD"]
            .map(|symbol| sourced(&sample(symbol, symbol, Crypto)));
        let [ada, bitcoin, ether] = &instruments;
        let mut source = FakeSource::default();
        source.ticker = SourceTicker {
            entries: vec![entry("eurusd"), entry("btcusd")],
            refused: vec!["ethusd".to_owned(), "xrpusd".to_owned()],
        };
        let read = ReadTicker {
            source: Arc::new(source),
        };
        let output = read.execute(&instruments).await.unwrap();
        assert_eq!(output.entries, [(bitcoin.id, entry("btcusd"))]);
        assert_eq!(output.missing, std::slice::from_ref(&ada.symbol));
        assert_eq!(output.refused, std::slice::from_ref(&ether.symbol));
    }

    #[tokio::test]
    async fn a_ticker_that_fails_is_the_source_s_failure() {
        let source = FakeSource::default();
        source.outage.set(true);
        let read = ReadTicker {
            source: Arc::new(source),
        };
        assert_code(read.execute(&[]).await, MarketsError::SOURCE_FAILED);
    }
}
