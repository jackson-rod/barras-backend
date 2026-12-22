//! `GetInstrument`: one instrument of the catalog (BAR-33 plan R11).

use std::sync::Arc;

use barras_kernel::InstrumentId;

use crate::domain::errors::MarketsError;
use crate::domain::instrument::Instrument;
use crate::ports::InstrumentStore;

/// The listed instrument with an id. A delisted one is not found, as one no instrument has.
pub struct GetInstrument {
    pub instruments: Arc<dyn InstrumentStore>,
}

impl GetInstrument {
    pub async fn execute(&self, id: InstrumentId) -> Result<Instrument, MarketsError> {
        self.instruments
            .listed(id)
            .await?
            .ok_or(MarketsError::InstrumentNotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::testing::{FakeInstruments, sample};

    fn get_instrument(store: &Arc<FakeInstruments>) -> GetInstrument {
        GetInstrument {
            instruments: store.clone(),
        }
    }

    #[tokio::test]
    async fn it_answers_the_listed_instrument_with_the_id() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let ether = sample("ETH-USD", "Ethereum", Crypto);
        let store = Arc::new(FakeInstruments::with([bitcoin.clone(), ether]));
        let found = get_instrument(&store).execute(bitcoin.id).await.unwrap();
        assert_eq!(found, bitcoin);
    }

    #[tokio::test]
    async fn a_delisted_instrument_is_not_found_as_one_no_instrument_has() {
        let dogecoin = sample("DOGE-USD", "Dogecoin", Crypto);
        let store = Arc::new(FakeInstruments::default().and_delisted([dogecoin.clone()]));
        for id in [dogecoin.id, InstrumentId::generate()] {
            let result = get_instrument(&store).execute(id).await;
            assert_code(result, MarketsError::INSTRUMENT_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let store = Arc::new(FakeInstruments::with([bitcoin.clone()]));
        store.outage.set(true);
        let result = get_instrument(&store).execute(bitcoin.id).await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
