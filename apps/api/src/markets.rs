//! Markets' ports as `barras-api` wires them (BAR-33 plan S5): Postgres keeps the catalog of
//! instruments, read on the read pool, and with it the prices `barras-ingest` writes. Whom those are
//! owed to comes from the provider that brings them (BAR-36 plan, task 1).

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::MarketsUseCases;
use barras_adapter_postgres::{MarketsInstrumentRepository, MarketsMarketRepository, Pools};
use barras_adapter_providers::BITSTAMP_ATTRIBUTION;
use barras_kernel::{Clock, InstrumentId, Page, PageLimit, SystemClock};
use barras_markets::application::{
    GetInstrument, GetMarket, ListInstruments, ListMarkets, ListPopular,
};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::instrument::{Instrument, InstrumentFilter, SourcedInstrument};
use barras_markets::domain::market_listing::{Attribution, MarketListing, QuotedInstrument};
use barras_markets::ports::{InstrumentStore, MarketStore};
use time::OffsetDateTime;

/// The catalog's code of the source whose attribution the providers adapter gives.
const BITSTAMP: &str = "bitstamp";

/// Every port markets' use cases take, and the clock they read.
pub struct MarketsPorts {
    instruments: Arc<dyn InstrumentStore>,
    markets: Arc<dyn MarketStore>,
    clock: Arc<dyn Clock>,
}

impl MarketsPorts {
    /// The catalog and its prices on the read pool of `pools`, at the time `clock` gives:
    /// identity's own, in the binary. Nothing connects until one is used.
    pub fn wire(pools: &Pools, clock: Arc<dyn Clock>) -> Self {
        Self {
            instruments: Arc::new(MarketsInstrumentRepository::new(pools)),
            markets: Arc::new(MarketsMarketRepository::new(pools)),
            clock,
        }
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        Self {
            instruments: Arc::new(Unwired),
            markets: Arc::new(Unwired),
            clock: Arc::new(SystemClock),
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
            list_markets: ListMarkets {
                markets: Arc::clone(&self.markets),
            },
            list_popular: ListPopular {
                markets: Arc::clone(&self.markets),
                clock: Arc::clone(&self.clock),
            },
            get_market: GetMarket {
                markets: Arc::clone(&self.markets),
                attributions: vec![(BITSTAMP, owed_to(BITSTAMP_ATTRIBUTION))],
            },
        }
    }

    /// The use case of one listed instrument, on which capital's catalog is bridged.
    pub(crate) fn get_instrument(&self) -> GetInstrument {
        GetInstrument {
            instruments: Arc::clone(&self.instruments),
        }
    }
}

fn owed_to(provider: barras_adapter_providers::Attribution) -> Attribution {
    Attribution {
        source: provider.source,
        text: provider.text,
        link: provider.link,
    }
}

/// The stores of the offline app: each call answers unavailable.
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

#[async_trait]
impl MarketStore for Unwired {
    async fn page(
        &self,
        _filter: &InstrumentFilter,
        _after: Option<InstrumentId>,
        _limit: PageLimit,
    ) -> Result<Page<MarketListing>, MarketsError> {
        Err(unavailable())
    }

    async fn popular(
        &self,
        _quoted_after: OffsetDateTime,
        _limit: u32,
    ) -> Result<Vec<MarketListing>, MarketsError> {
        Err(unavailable())
    }

    async fn one(&self, _id: InstrumentId) -> Result<Option<QuotedInstrument>, MarketsError> {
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

        let every = ListInstrumentsInput {
            filter: InstrumentFilter::default(),
            limit: PageLimit::DEFAULT,
            after: None,
        };
        let list = use_cases.list_instruments.execute(every.clone()).await;
        let read = use_cases
            .get_instrument
            .execute(InstrumentId::generate())
            .await;

        let sourced = Unwired.sourced("bitstamp").await;
        let markets = use_cases.list_markets.execute(every).await;
        let popular = use_cases.list_popular.execute().await;
        let market = use_cases.get_market.execute(InstrumentId::generate()).await;

        assert_eq!(list.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(sourced.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(read.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(markets.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(popular.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(market.unwrap_err().code(), MarketsError::UNAVAILABLE);
    }
}
