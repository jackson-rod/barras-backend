//! The fake of Mercados' reads, over the fakes of the catalog, the quotes and the bars, which keeps
//! the ranking of the trends too (`trends`).

use std::sync::Arc;

use async_trait::async_trait;
use barras_kernel::{InstrumentId, Page, PageLimit};
use time::OffsetDateTime;

use super::trends::FakeTrends;
use super::{FAKE_SOURCE, FakeBars, FakeInstruments, FakeQuotes};
use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::domain::instrument::{Instrument, InstrumentFilter};
use crate::domain::instrument_class::InstrumentClass;
use crate::domain::market_listing::{MarketListing, QuotedInstrument, SPARKLINE_CLOSES};
use crate::domain::trend::TrendingInstrument;
use crate::ports::{InstrumentStore, MarketStore};

/// Mercados in memory: what the three stores hold, joined. The catalog's outage is its own.
#[derive(Debug, Default)]
pub struct FakeMarkets {
    pub instruments: Arc<FakeInstruments>,
    pub quotes: Arc<FakeQuotes>,
    pub bars: Arc<FakeBars>,
    pub(super) trends: FakeTrends,
}

impl FakeMarkets {
    /// Mercados over the catalog, with no quote and no bar yet.
    pub fn of(instruments: FakeInstruments) -> Self {
        let every = instruments.entries.iter().map(|entry| &entry.instrument);
        let bars = Arc::new(FakeBars::over(every));
        Self {
            quotes: Arc::new(FakeQuotes::over(bars.clone())),
            bars,
            instruments: Arc::new(instruments),
            trends: FakeTrends::default(),
        }
    }

    fn quoted(
        &self,
        instrument: Instrument,
        delisted_at: Option<OffsetDateTime>,
    ) -> QuotedInstrument {
        QuotedInstrument {
            delisted_at,
            source: (instrument.class == InstrumentClass::Crypto).then(|| FAKE_SOURCE.to_owned()),
            quote: self.quotes.of(instrument.id),
            instrument,
        }
    }

    /// The listing of the instrument with the id, listed or delisted; none when none has it.
    pub(super) fn listing_of(&self, id: InstrumentId) -> Option<MarketListing> {
        let entry = self.instruments.entry(id)?;
        Some(self.listing(entry.instrument.clone(), entry.delisted_at))
    }

    fn listing(
        &self,
        instrument: Instrument,
        delisted_at: Option<OffsetDateTime>,
    ) -> MarketListing {
        let hours = self.bars.of(instrument.id, BarInterval::Hour);
        let older = hours.len().saturating_sub(SPARKLINE_CLOSES as usize);
        MarketListing {
            sparkline: hours[older..]
                .iter()
                .map(|bar| bar.figures().close)
                .collect(),
            market: self.quoted(instrument, delisted_at),
        }
    }
}

#[async_trait]
impl MarketStore for FakeMarkets {
    async fn page(
        &self,
        filter: &InstrumentFilter,
        after: Option<InstrumentId>,
        limit: PageLimit,
    ) -> Result<Page<MarketListing>, MarketsError> {
        let page = self.instruments.page(filter, after, limit).await?;
        Ok(page.map(|instrument| self.listing(instrument, None)))
    }

    async fn popular(
        &self,
        quoted_after: OffsetDateTime,
        limit: u32,
    ) -> Result<Vec<MarketListing>, MarketsError> {
        self.instruments.outage.check()?;
        let mut ranked: Vec<_> = self
            .instruments
            .listed_ones()
            .filter(|instrument| instrument.class == InstrumentClass::Crypto)
            .filter_map(|instrument| Some((self.quotes.of(instrument.id)?, instrument)))
            .filter(|(quote, _)| quote.at > quoted_after)
            .collect();
        ranked.sort_by(|(one, _), (other, _)| {
            let by_volume = other.quote_volume_24h.cmp(&one.quote_volume_24h);
            by_volume.then(one.instrument.cmp(&other.instrument))
        });
        ranked.truncate(limit as usize);
        Ok(ranked
            .into_iter()
            .map(|(_, instrument)| self.listing(instrument.clone(), None))
            .collect())
    }

    async fn one(&self, id: InstrumentId) -> Result<Option<TrendingInstrument>, MarketsError> {
        self.instruments.outage.check()?;
        let entry = self.instruments.entry(id);
        Ok(entry.map(|entry| TrendingInstrument {
            market: self.quoted(entry.instrument.clone(), entry.delisted_at),
            trend: self.trend_of(id).filter(|_| entry.delisted_at.is_none()),
        }))
    }
}
