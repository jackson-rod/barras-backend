//! `ListSourcedInstruments`: the instruments a source prices (BAR-34 plan S4).

use std::sync::Arc;

use crate::domain::errors::MarketsError;
use crate::domain::instrument::SourcedInstrument;
use crate::ports::InstrumentStore;

/// The listed instruments of a source, by symbol: what a feed's run and a job of bars work on.
pub struct ListSourcedInstruments {
    pub instruments: Arc<dyn InstrumentStore>,
}

impl ListSourcedInstruments {
    pub async fn execute(&self, source: &str) -> Result<Vec<SourcedInstrument>, MarketsError> {
        self.instruments.sourced(source).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::testing::{FAKE_SOURCE, FakeInstruments, sample, sourced};

    #[tokio::test]
    async fn it_lists_by_symbol_what_the_source_prices_and_no_delisted_one() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let ether = sample("ETH-USD", "Ethereum", Crypto);
        let store = FakeInstruments::with([
            ether.clone(),
            sample("GEB", "Energia", Stocks),
            bitcoin.clone(),
        ])
        .and_delisted([sample("DOGE-USD", "Dogecoin", Crypto)]);
        let list = ListSourcedInstruments {
            instruments: Arc::new(store),
        };
        let listed = list.execute(FAKE_SOURCE).await.unwrap();
        assert_eq!(listed, [sourced(&bitcoin), sourced(&ether)]);
        assert_eq!(listed[0].pair, "btcusd");
        assert_eq!(list.execute("another").await.unwrap(), []);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let store = FakeInstruments::default();
        store.outage.set(true);
        let list = ListSourcedInstruments {
            instruments: Arc::new(store),
        };
        assert_code(list.execute(FAKE_SOURCE).await, MarketsError::UNAVAILABLE);
    }
}
