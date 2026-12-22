//! Markets' ports as `barras-api` wires them (BAR-33 plan S5): Postgres keeps the catalog of
//! instruments, read on the read pool.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::MarketsUseCases;
use barras_adapter_postgres::{MarketsInstrumentRepository, Pools};
use barras_kernel::{InstrumentId, Page, PageLimit};
use barras_markets::application::{GetInstrument, ListInstruments};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::instrument::{Instrument, InstrumentFilter, SourcedInstrument};
use barras_markets::ports::InstrumentStore;

/// Every port markets' use cases take.
pub struct MarketsPorts {
    instruments: Arc<dyn InstrumentStore>,
}

impl MarketsPorts {
    /// The catalog on the read pool of `pools`. Nothing connects until it is used.
    pub fn wire(pools: &Pools) -> Self {
        Self {
            instruments: Arc::new(MarketsInstrumentRepository::new(pools)),
        }
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        Self {
            instruments: Arc::new(Unwired),
        }
    }

    /// The use cases of the routes of markets, on these ports. It borrows them, since the catalog
    /// is not the routes' alone.
    pub(crate) fn use_cases(&self) -> MarketsUseCases {
        MarketsUseCases {
            list_instruments: ListInstruments {
                instruments: Arc::clone(&self.instruments),
            },
            get_instrument: self.get_instrument(),
        }
    }

    /// The use case of one listed instrument, on which capital's catalog is bridged.
    pub(crate) fn get_instrument(&self) -> GetInstrument {
        GetInstrument {
            instruments: Arc::clone(&self.instruments),
        }
    }
}

/// The catalog of the offline app: each call answers unavailable.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("markets is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

fn unavailable() -> MarketsError {
    MarketsError::Unavailable(Box::new(Unwired))
}

#[async_trait]
impl InstrumentStore for Unwired {
    async fn page(
        &self,
        _filter: &InstrumentFilter,
        _after: Option<InstrumentId>,
        _limit: PageLimit,
    ) -> Result<Page<Instrument>, MarketsError> {
        Err(unavailable())
    }

    async fn listed(&self, _id: InstrumentId) -> Result<Option<Instrument>, MarketsError> {
        Err(unavailable())
    }

    async fn sourced(&self, _source: &str) -> Result<Vec<SourcedInstrument>, MarketsError> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use barras_markets::application::ListInstrumentsInput;

    use super::*;

    // Each use case reaches a different method of the store. `sourced`, which only barras-ingest
    // asks, is asked here straight, so each method answers unavailable.
    #[tokio::test]
    async fn every_offline_use_case_answers_unavailable() {
        let use_cases = MarketsPorts::offline().use_cases();

        let list = use_cases
            .list_instruments
            .execute(ListInstrumentsInput {
                filter: InstrumentFilter::default(),
                limit: PageLimit::DEFAULT,
                after: None,
            })
            .await;
        let read = use_cases
            .get_instrument
            .execute(InstrumentId::generate())
            .await;

        let sourced = Unwired.sourced("bitstamp").await;

        assert_eq!(list.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(sourced.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(read.unwrap_err().code(), MarketsError::UNAVAILABLE);
    }
}
