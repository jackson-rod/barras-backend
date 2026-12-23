//! News' ports as `barras-api` wires them (BAR-37 plan, task 6): Postgres keeps the headlines that
//! `barras-ingest` writes, read on the read pool. Whom they are owed to comes from the provider
//! that brings them.

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::NewsUseCases;
use barras_adapter_postgres::{HeadlineRepository, Pools};
use barras_adapter_providers::EL_ESPECTADOR_ATTRIBUTION;
use barras_kernel::{Clock, InstrumentId, SystemClock};
use barras_news::application::ListHeadlines;
use barras_news::domain::errors::NewsError;
use barras_news::domain::headline::{Attribution, HeadlineId, ListedHeadline, TaggedHeadline};
use barras_news::ports::HeadlineStore;
use time::OffsetDateTime;

/// Whom the headlines are owed to: the list and an instrument's page credit it alike.
const OWED: Attribution = Attribution {
    source: EL_ESPECTADOR_ATTRIBUTION.source,
    text: EL_ESPECTADOR_ATTRIBUTION.text,
    link: EL_ESPECTADOR_ATTRIBUTION.link,
};

/// Every port news' use case takes, and the clock it reads.
pub struct NewsPorts {
    headlines: Arc<dyn HeadlineStore>,
    clock: Arc<dyn Clock>,
}

impl NewsPorts {
    /// The headlines on the read pool of `pools`, at the time `clock` gives: identity's own, in
    /// the binary. Nothing connects until one is used.
    pub fn wire(pools: &Pools, clock: Arc<dyn Clock>) -> Self {
        Self {
            headlines: Arc::new(HeadlineRepository::new(pools)),
            clock,
        }
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        Self {
            headlines: Arc::new(Unwired),
            clock: Arc::new(SystemClock),
        }
    }

    /// The use case of the route of news, on these ports.
    pub(crate) fn use_cases(&self) -> NewsUseCases {
        NewsUseCases {
            list_headlines: self.list_headlines(),
        }
    }

    /// The use case of the headlines, on which those of an instrument's page are bridged.
    pub(crate) fn list_headlines(&self) -> ListHeadlines {
        ListHeadlines {
            headlines: Arc::clone(&self.headlines),
            attribution: OWED,
            clock: Arc::clone(&self.clock),
        }
    }
}

/// The store of the offline app: each call answers unavailable.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("news is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

#[async_trait]
impl HeadlineStore for Unwired {
    async fn record(
        &self,
        _headlines: &[TaggedHeadline],
        _fetched_at: OffsetDateTime,
    ) -> Result<u64, NewsError> {
        Err(NewsError::Unavailable(Box::new(Self)))
    }

    async fn newest(
        &self,
        _instrument: Option<InstrumentId>,
        _after: Option<HeadlineId>,
        _limit: u32,
    ) -> Result<Vec<ListedHeadline>, NewsError> {
        Err(NewsError::Unavailable(Box::new(Self)))
    }

    async fn tagged_counts(
        &self,
        _published_after: OffsetDateTime,
    ) -> Result<HashMap<InstrumentId, u32>, NewsError> {
        Err(NewsError::Unavailable(Box::new(Self)))
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError as _, Entitlements};
    use barras_news::application::ListHeadlinesInput;

    use super::*;

    #[tokio::test]
    async fn the_offline_ports_answer_unavailable() {
        let input = ListHeadlinesInput {
            instrument: None,
            after: None,
            entitlements: Entitlements::lite(),
        };

        let listed = NewsPorts::offline().list_headlines().execute(input).await;
        // Only barras-ingest writes and counts, so these methods are asked here straight.
        let recorded = Unwired.record(&[], OffsetDateTime::UNIX_EPOCH).await;
        let counted = Unwired.tagged_counts(OffsetDateTime::UNIX_EPOCH).await;

        assert_eq!(listed.unwrap_err().code(), NewsError::UNAVAILABLE);
        assert_eq!(recorded.unwrap_err().code(), NewsError::UNAVAILABLE);
        assert_eq!(counted.unwrap_err().code(), NewsError::UNAVAILABLE);
    }
}
