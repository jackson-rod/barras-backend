//! The fakes of the trends: Mercados' own fake keeps the ranking, over what it holds; and the
//! news and the publisher of a run.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Mutex;

use async_trait::async_trait;
use barras_kernel::{InstrumentId, bogota_date, bogota_midnight};
use time::OffsetDateTime;

use super::market_data::{each_once, lock};
use super::{FakeMarkets, Outage};
use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::domain::trend::{TOP, Trend, TrendActivity, TrendListing, TrendRanking, TrendsTop};
use crate::domain::trend_history::TrendPoint;
use crate::ports::{HeadlineCounts, TrendPublisher, TrendStore};

/// The last ranking and those of the hours, in memory.
#[derive(Debug, Default)]
pub(super) struct FakeTrends {
    last: Mutex<Option<TrendRanking>>,
    hours: Mutex<HashMap<OffsetDateTime, TrendRanking>>,
}

impl FakeMarkets {
    /// The ranking kept as that of the hour.
    pub fn trends_of_hour(&self, hour: OffsetDateTime) -> Option<TrendRanking> {
        lock(&self.trends.hours).get(&hour).cloned()
    }

    /// The instrument's trend in the last ranking, delisted since or not; none when it lacks it.
    pub(super) fn trend_of(&self, id: InstrumentId) -> Option<Trend> {
        let last = lock(&self.trends.last);
        let ranking = last.as_ref()?;
        let one = ranking.items.iter().find(|one| one.instrument == id)?;
        Some(Trend {
            rank: one.rank,
            score: one.score,
            reasons: one.reasons.clone(),
            computed_at: ranking.computed_at,
        })
    }
}

#[async_trait]
impl TrendStore for FakeMarkets {
    async fn activity(
        &self,
        quoted_after: OffsetDateTime,
        days: Range<OffsetDateTime>,
    ) -> Result<Vec<TrendActivity>, MarketsError> {
        self.instruments.outage.check()?;
        let quoted = self.instruments.listed_ones().filter_map(|instrument| {
            let quote = self.quotes.of(instrument.id)?;
            (quote.at > quoted_after).then_some((instrument, quote))
        });
        Ok(quoted
            .map(|(instrument, quote)| TrendActivity {
                instrument: instrument.id,
                symbol: instrument.symbol.clone(),
                change_24h: quote.change_24h,
                volume_24h: quote.volume_24h,
                quote_volume_24h: quote.quote_volume_24h,
                daily_volumes: self
                    .bars
                    .of(instrument.id, BarInterval::Day)
                    .iter()
                    .filter(|day| days.contains(&day.starts_at()))
                    .map(|day| day.figures().volume)
                    .collect(),
            })
            .collect())
    }

    async fn replace(&self, ranking: &TrendRanking) -> Result<Vec<InstrumentId>, MarketsError> {
        self.instruments.outage.check()?;
        each_once(ranking.items.iter().map(|one| one.instrument))?;
        // An empty ranking leaves the hour to the next run, as one that writes no row does.
        if !ranking.items.is_empty() {
            let mut hours = lock(&self.trends.hours);
            hours
                .entry(ranking.computed_at.truncate_to_hour())
                .or_insert_with(|| ranking.clone());
        }
        let last = lock(&self.trends.last).replace(ranking.clone());
        let last = last.into_iter().flat_map(|last| last.items);
        Ok(last.take(TOP as usize).map(|one| one.instrument).collect())
    }

    async fn list(&self, limit: u32) -> Result<Vec<TrendListing>, MarketsError> {
        self.instruments.outage.check()?;
        let Some(ranking) = lock(&self.trends.last).clone() else {
            return Ok(vec![]);
        };
        let listed = ranking.items.into_iter().filter_map(|one| {
            let listing = self.listing_of(one.instrument)?;
            let trend = self.trend_of(one.instrument)?;
            let is_listed = listing.market.delisted_at.is_none();
            is_listed.then_some(TrendListing { listing, trend })
        });
        Ok(listed.take(limit as usize).collect())
    }

    async fn history(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        starts: Range<OffsetDateTime>,
    ) -> Result<Option<Vec<TrendPoint>>, MarketsError> {
        self.instruments.outage.check()?;
        if self.instruments.entry(instrument).is_none() {
            return Ok(None);
        }
        let mut points: BTreeMap<OffsetDateTime, TrendPoint> = BTreeMap::new();
        for (hour, ranking) in lock(&self.trends.hours).iter() {
            let one = ranking
                .items
                .iter()
                .find(|one| one.instrument == instrument);
            let Some(one) = one.filter(|_| starts.contains(hour)) else {
                continue;
            };
            let starts_at = match interval {
                BarInterval::Minute | BarInterval::Hour => *hour,
                BarInterval::Day => bogota_midnight(bogota_date(*hour)),
            };
            let point = TrendPoint {
                starts_at,
                rank: one.rank,
                score: one.score,
            };
            let best = points.entry(starts_at).or_insert(point);
            if (point.rank, best.score) < (best.rank, point.score) {
                *best = point;
            }
        }
        Ok(Some(points.into_values().collect()))
    }

    async fn prune_history(&self, before: OffsetDateTime) -> Result<u64, MarketsError> {
        self.instruments.outage.check()?;
        let mut deleted = 0;
        lock(&self.trends.hours).retain(|hour, ranking| {
            let kept = *hour >= before;
            if !kept {
                deleted += ranking.items.len() as u64;
            }
            kept
        });
        Ok(deleted)
    }
}

/// When each headline that names an instrument was published.
#[derive(Debug, Default)]
pub struct FakeHeadlineCounts {
    published: Mutex<Vec<(InstrumentId, OffsetDateTime)>>,
    pub outage: Outage,
}

impl FakeHeadlineCounts {
    /// Publishes a headline that names the instrument.
    pub fn publish(&self, instrument: InstrumentId, at: OffsetDateTime) {
        lock(&self.published).push((instrument, at));
    }
}

#[async_trait]
impl HeadlineCounts for FakeHeadlineCounts {
    async fn since(
        &self,
        published_after: OffsetDateTime,
    ) -> Result<HashMap<InstrumentId, u32>, MarketsError> {
        self.outage.check()?;
        let mut counts = HashMap::new();
        for (instrument, at) in lock(&self.published).iter() {
            if *at > published_after {
                *counts.entry(*instrument).or_default() += 1;
            }
        }
        Ok(counts)
    }
}

/// The tops published, in order.
#[derive(Debug, Default)]
pub struct FakeTrendPublisher {
    published: Mutex<Vec<TrendsTop>>,
    pub outage: Outage,
}

impl FakeTrendPublisher {
    pub fn published(&self) -> Vec<TrendsTop> {
        lock(&self.published).clone()
    }
}

#[async_trait]
impl TrendPublisher for FakeTrendPublisher {
    async fn publish(&self, top: &TrendsTop) -> Result<(), MarketsError> {
        self.outage.check()?;
        lock(&self.published).push(top.clone());
        Ok(())
    }
}
