//! `ListTrends`: the trends, the same list for everyone (BAR-32 spec §3.11).

use std::sync::Arc;

use barras_kernel::{Clock, Entitlements, Feature, PageLimit};
use time::OffsetDateTime;

use crate::domain::errors::MarketsError;
use crate::domain::market_listing::{Attribution, SourceAttributions};
use crate::domain::trend::{TOP, TrendListing};
use crate::ports::TrendStore;

/// The first of the ranking: 50 at most with `AllSuggestions`, and the top without it. The plan
/// decides how much of the list is seen, never what it says (ADR-0022). A ranking 24 hours old or
/// older, which a job that stopped left, counts as none (BAR-38 plan R12).
pub struct ListTrends {
    pub trends: Arc<dyn TrendStore>,
    pub attributions: SourceAttributions,
    pub clock: Arc<dyn Clock>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListTrendsOutput {
    pub items: Vec<TrendListing>,
    /// Whether others were ranked, whatever the plan lets the person see.
    pub more: bool,
    /// None when nothing is ranked (BAR-38 plan R8).
    pub computed_at: Option<OffsetDateTime>,
    /// Whom the prices shown are owed to.
    pub attributions: Vec<Attribution>,
}

impl ListTrends {
    pub async fn execute(
        &self,
        entitlements: Entitlements,
    ) -> Result<ListTrendsOutput, MarketsError> {
        let now = self.clock.now();
        let sees_all = entitlements.allows(Feature::AllSuggestions, now);
        let limit = if sees_all { PageLimit::MAX } else { TOP };
        // One past the limit, to know whether others follow.
        let mut items = self.trends.list(limit + 1).await?;
        // The instruments of a ranking share its time, so all are kept or none.
        items.retain(|one| one.trend.is_current_at(now));
        let more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let sources = items.iter().map(|one| one.listing.market.source.as_deref());
        Ok(ListTrendsOutput {
            attributions: self.attributions.of_each(sources),
            computed_at: items.first().map(|one| one.trend.computed_at),
            more,
            items,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{FixedClock, Plan};
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument::Instrument;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::domain::trend::{RankedInstrument, TrendRanking};
    use crate::testing::{FAKE_SOURCE, FakeInstruments, FakeMarkets, sample};

    const NOW: OffsetDateTime = datetime!(2026-12-23 20:05 UTC);

    const OWED: Attribution = Attribution {
        source: "Bitstamp",
        text: "Market data by Bitstamp",
        link: "https://www.bitstamp.net",
    };

    /// A ranking of as many instruments, in the order they come in.
    async fn ranked(instruments: u32) -> (Arc<FakeMarkets>, ListTrends) {
        let catalog: Vec<Instrument> = (0..instruments)
            .map(|n| sample(&format!("C{n}-USD"), "Crypto", Crypto))
            .collect();
        let items = catalog.iter().zip(1..).map(|(one, rank)| RankedInstrument {
            instrument: one.id,
            symbol: one.symbol.clone(),
            rank,
            score: 50,
            reasons: vec![],
        });
        let ranking = TrendRanking {
            computed_at: NOW,
            items: items.collect(),
        };
        let markets = Arc::new(FakeMarkets::of(FakeInstruments::with(catalog)));
        markets.replace(&ranking).await.unwrap();
        let use_case = ListTrends {
            trends: markets.clone(),
            attributions: SourceAttributions(vec![(FAKE_SOURCE, OWED)]),
            clock: Arc::new(FixedClock::new(NOW)),
        };
        (markets, use_case)
    }

    #[tokio::test]
    async fn a_plan_sees_the_top_and_the_one_with_all_suggestions_50() {
        let (lite, pro) = (Entitlements::lite(), Entitlements::new(Plan::Pro, None));
        for (instruments, plan, seen, more) in [
            (9, lite, 8, true),
            (8, lite, 8, false),
            (9, pro, 9, false),
            (50, pro, 50, false),
            (51, pro, 50, true),
        ] {
            let (_, use_case) = ranked(instruments).await;
            let output = use_case.execute(plan).await.unwrap();
            assert_eq!((output.items.len(), output.more), (seen, more));
            let ranks = output.items.iter().map(|one| one.trend.rank);
            assert!(ranks.eq(1..=seen as u32));
            assert_eq!(output.computed_at, Some(NOW));
            assert_eq!(output.attributions, [OWED]);
        }
    }

    #[tokio::test]
    async fn an_empty_list_has_no_time_and_owes_nobody() {
        let (_, use_case) = ranked(0).await;
        let output = use_case.execute(Entitlements::lite()).await.unwrap();
        let empty = ListTrendsOutput {
            items: vec![],
            more: false,
            computed_at: None,
            attributions: vec![],
        };
        assert_eq!(output, empty);
    }

    #[tokio::test]
    async fn a_ranking_24_hours_old_counts_as_none() {
        let last_seen = NOW + time::Duration::DAY - time::Duration::SECOND;
        for (now, seen, computed_at) in [
            (last_seen, 8, Some(NOW)),
            (NOW + time::Duration::DAY, 0, None),
        ] {
            let (_, use_case) = ranked(9).await;
            let use_case = ListTrends {
                clock: Arc::new(FixedClock::new(now)),
                ..use_case
            };

            let output = use_case.execute(Entitlements::lite()).await.unwrap();

            assert_eq!(output.items.len(), seen);
            assert_eq!(output.computed_at, computed_at);
            // Nobody is told of others, nor of a source, beside an empty list.
            assert_eq!(output.more, seen > 0);
            assert_eq!(output.attributions.len(), usize::from(seen > 0));
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let (markets, use_case) = ranked(1).await;
        markets.instruments.outage.set(true);
        let result = use_case.execute(Entitlements::lite()).await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
