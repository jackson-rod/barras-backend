//! `ScoreTrends`: a run of the trends (BAR-32 spec §3.11).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use barras_kernel::{Clock, both};

use crate::domain::errors::MarketsError;
use crate::domain::trend::{self, TrendSignals};
use crate::ports::{HeadlineCounts, TrendPublisher, TrendStore};

/// Ranks every listed instrument with a quote of the last 24 hours, keeps the ranking in place of the
/// last one, and publishes its top when the instruments there, or their order, changed, or while the
/// last top is untold. Without such a quote the ranking is empty. When anything cannot be read, or
/// the ranking cannot be kept, the last one stays whole. Its runs go one after the other.
pub struct ScoreTrends {
    trends: Arc<dyn TrendStore>,
    headlines: Arc<dyn HeadlineCounts>,
    publisher: Arc<dyn TrendPublisher>,
    clock: Arc<dyn Clock>,
    /// Whether the apps may not have been told of the last top: at start, when nobody here knows,
    /// and after a run that did not publish the one it changed (BAR-38 plan R7).
    untold: AtomicBool,
}

/// What a run did, for its caller to log.
#[derive(Debug)]
pub struct ScoreTrendsOutput {
    /// How many instruments were ranked.
    pub scored: usize,
    pub top: TopChange,
}

/// What the apps were told of the top.
#[derive(Debug)]
pub enum TopChange {
    /// Nothing: it is as it was.
    Unchanged,
    Published,
    /// The apps were not told, which fails no run: the ranking is kept, an app reads it when it
    /// opens the list, and the next run tells them (BAR-38 plan R7).
    Unpublished(MarketsError),
}

impl ScoreTrends {
    pub fn new(
        trends: Arc<dyn TrendStore>,
        headlines: Arc<dyn HeadlineCounts>,
        publisher: Arc<dyn TrendPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            trends,
            headlines,
            publisher,
            clock,
            untold: AtomicBool::new(true),
        }
    }

    pub async fn execute(&self) -> Result<ScoreTrendsOutput, MarketsError> {
        let now = self.clock.now();
        let since = trend::current_after(now);
        let activity = self.trends.activity(since, trend::surge_days(now));
        let (activity, headlines) = both(activity, self.headlines.since(since)).await;
        let (activity, headlines) = (activity?, headlines?);
        let signals = activity.into_iter().map(|activity| TrendSignals {
            headlines: headlines
                .get(&activity.instrument)
                .copied()
                .unwrap_or_default(),
            activity,
        });
        let ranking = trend::score(signals.collect(), now);

        // From before the ranking is kept until its top is told, so that a run cut short in between
        // leaves the top to the next.
        let was_untold = self.untold.swap(true, Ordering::Relaxed);
        let last_top = self.trends.replace(&ranking).await?;

        let top = ranking.top();
        let changed = !top.items.iter().map(|one| one.instrument).eq(last_top);
        let top = if !changed && !was_untold {
            TopChange::Unchanged
        } else if let Err(error) = self.publisher.publish(&top).await {
            TopChange::Unpublished(error)
        } else {
            TopChange::Published
        };
        let untold = matches!(top, TopChange::Unpublished(_));
        self.untold.store(untold, Ordering::Relaxed);
        Ok(ScoreTrendsOutput {
            scored: ranking.items.len(),
            top,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{FixedClock, InstrumentId};
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar::InstrumentBar;
    use crate::domain::bar_interval::BarInterval;
    use crate::domain::instrument::Instrument;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::domain::market_change::MarketChange;
    use crate::domain::trend::{TrendReason, TrendsTop};
    use crate::ports::{BarStore, QuoteStore};
    use crate::testing::{
        FakeHeadlineCounts, FakeInstruments, FakeMarkets, FakeTrendPublisher, sample, sample_bar,
        sample_quote,
    };

    const NOW: OffsetDateTime = datetime!(2026-12-23 20:05 UTC);

    struct Held {
        markets: Arc<FakeMarkets>,
        headlines: Arc<FakeHeadlineCounts>,
        publisher: Arc<FakeTrendPublisher>,
        clock: Arc<FixedClock>,
        /// One for every run, as the job keeps one.
        use_case: ScoreTrends,
    }

    impl Held {
        fn of(listed: &[Instrument], delisted: &[Instrument]) -> Self {
            let catalog = FakeInstruments::with(listed.to_vec()).and_delisted(delisted.to_vec());
            Self::over(Arc::new(FakeMarkets::of(catalog)))
        }

        /// A process that has just started, over what these markets hold.
        fn over(markets: Arc<FakeMarkets>) -> Self {
            let headlines = Arc::<FakeHeadlineCounts>::default();
            let publisher = Arc::<FakeTrendPublisher>::default();
            let clock = Arc::new(FixedClock::new(NOW));
            Self {
                use_case: ScoreTrends::new(
                    markets.clone(),
                    headlines.clone(),
                    publisher.clone(),
                    clock.clone(),
                ),
                markets,
                headlines,
                publisher,
                clock,
            }
        }

        async fn quote(&self, instrument: &Instrument, percent: i64, at: OffsetDateTime) {
            let mut quote = sample_quote(instrument.id, 5, at);
            quote.change_24h = MarketChange::new(percent.into()).unwrap();
            self.markets.quotes.save(&[quote]).await.unwrap();
        }

        async fn run_at(&self, now: OffsetDateTime) -> Result<ScoreTrendsOutput, MarketsError> {
            self.clock.set(now);
            self.use_case.execute().await
        }

        /// The instruments of the list, in its order, each with its rank.
        async fn ranked(&self) -> Vec<(InstrumentId, u32)> {
            let list = self.markets.list(50).await.unwrap();
            let ranked = list.iter().map(|one| (one.listing.id(), one.trend.rank));
            ranked.collect()
        }

        /// The instruments of each top published, in order.
        fn published(&self) -> Vec<Vec<InstrumentId>> {
            let tops = self.publisher.published();
            tops.iter()
                .map(|top| top.items.iter().map(|one| one.instrument).collect())
                .collect()
        }
    }

    fn crypto(symbol: &str) -> Instrument {
        sample(symbol, symbol, Crypto)
    }

    #[tokio::test]
    async fn it_ranks_the_listed_instruments_quoted_in_the_last_24_hours() {
        let [bitcoin, ether, old, unquoted, gone] =
            ["BTC-USD", "ETH-USD", "OLD-USD", "NEW-USD", "DOGE-USD"].map(crypto);
        let listed = [&bitcoin, &ether, &old, &unquoted].map(Clone::clone);
        let held = Held::of(&listed, std::slice::from_ref(&gone));
        held.quote(&bitcoin, 1, NOW).await;
        let oldest = NOW - Duration::DAY;
        held.quote(&ether, -6, oldest + Duration::SECOND).await;
        held.quote(&old, 9, oldest).await;
        held.quote(&gone, 9, NOW).await;

        let output = held.run_at(NOW).await.unwrap();

        assert_eq!(output.scored, 2);
        assert_eq!(held.ranked().await, [(ether.id, 1), (bitcoin.id, 2)]);
        let list = held.markets.list(50).await.unwrap();
        assert_eq!(list[0].trend.reasons, [TrendReason::PriceDown]);
        assert!(list.iter().all(|one| one.trend.computed_at == NOW));
    }

    #[tokio::test]
    async fn the_surge_and_the_news_come_from_the_days_and_the_24_hours_before() {
        let [quiet, surging, named] = ["A-USD", "B-USD", "C-USD"].map(crypto);
        let held = Held::of(&[quiet.clone(), surging.clone(), named.clone()], &[]);
        for one in [&quiet, &surging, &named] {
            held.quote(one, 0, NOW).await;
        }
        // Each sample trades 10 in its 24 hours, and 1 in a day.
        let last = datetime!(2026-12-21 05:00 UTC);
        let days = (0..7).map(|back| InstrumentBar {
            instrument: surging.id,
            bar: sample_bar(BarInterval::Day, last - Duration::days(back)),
        });
        let days: Vec<_> = days.collect();
        held.markets.bars.save(&days).await.unwrap();
        held.headlines.publish(named.id, NOW - Duration::HOUR);
        held.headlines.publish(quiet.id, NOW - Duration::DAY);

        held.run_at(NOW).await.unwrap();

        let list = held.markets.list(50).await.unwrap();
        let reasons: Vec<_> = list
            .iter()
            .map(|one| (one.listing.id(), one.trend.reasons.clone()))
            .collect();
        assert_eq!(
            reasons,
            [
                (surging.id, vec![TrendReason::VolumeSurge]),
                (named.id, vec![TrendReason::InTheNews]),
                (quiet.id, vec![]),
            ]
        );
    }

    #[tokio::test]
    async fn the_top_is_published_when_its_order_changes_and_not_otherwise() {
        let [bitcoin, ether] = ["BTC-USD", "ETH-USD"].map(crypto);
        let held = Held::of(&[bitcoin.clone(), ether.clone()], &[]);

        // Its first run tells the apps, though there is nothing to rank.
        held.run_at(NOW).await.unwrap();
        let nothing = held.run_at(NOW).await.unwrap();
        assert!(matches!(nothing.top, TopChange::Unchanged), "{nothing:?}");

        held.quote(&bitcoin, 2, NOW).await;
        held.quote(&ether, 1, NOW).await;
        let first = held.run_at(NOW).await.unwrap();
        assert!(matches!(first.top, TopChange::Published), "{first:?}");
        // A move that changes no place is no news.
        held.quote(&bitcoin, 3, NOW).await;
        let same = held.run_at(NOW).await.unwrap();
        assert!(matches!(same.top, TopChange::Unchanged), "{same:?}");
        held.quote(&ether, 4, NOW).await;
        held.run_at(NOW).await.unwrap();
        // The quotes are a day old: the list is empty, and the apps hear of it.
        held.run_at(NOW + Duration::DAY).await.unwrap();

        let expected = [
            vec![],
            vec![bitcoin.id, ether.id],
            vec![ether.id, bitcoin.id],
            vec![],
        ];
        assert_eq!(held.published(), expected);
        assert_eq!(held.ranked().await, []);
    }

    #[tokio::test]
    async fn a_top_that_cannot_be_published_fails_no_run_and_the_next_run_tells_it_once() {
        let bitcoin = crypto("BTC-USD");
        let held = Held::of(std::slice::from_ref(&bitcoin), &[]);
        held.quote(&bitcoin, 2, NOW).await;
        held.publisher.outage.set(true);

        let output = held.run_at(NOW).await.unwrap();

        let TopChange::Unpublished(error) = output.top else {
            panic!("{output:?}");
        };
        assert_code::<()>(Err(error), MarketsError::UNAVAILABLE);
        assert_eq!(held.ranked().await, [(bitcoin.id, 1)]);

        // Nothing changes from here on, and it is still untold after a second failure.
        held.run_at(NOW).await.unwrap();
        held.publisher.outage.set(false);
        let next = held.run_at(NOW).await.unwrap();
        assert!(matches!(next.top, TopChange::Published), "{next:?}");
        let third = held.run_at(NOW).await.unwrap();
        assert!(matches!(third.top, TopChange::Unchanged), "{third:?}");
        assert_eq!(held.published(), [[bitcoin.id]]);
    }

    #[tokio::test]
    async fn a_process_that_starts_tells_the_top_it_finds_once() {
        let bitcoin = crypto("BTC-USD");
        let held = Held::of(std::slice::from_ref(&bitcoin), &[]);
        held.quote(&bitcoin, 2, NOW).await;
        held.run_at(NOW).await.unwrap();

        let restarted = Held::over(held.markets.clone());
        restarted.run_at(NOW).await.unwrap();
        restarted.run_at(NOW).await.unwrap();

        assert_eq!(restarted.published(), [[bitcoin.id]]);
    }

    /// A publisher that never answers.
    struct Stuck;

    #[async_trait::async_trait]
    impl TrendPublisher for Stuck {
        async fn publish(&self, _: &TrendsTop) -> Result<(), MarketsError> {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn a_run_cut_short_as_it_publishes_leaves_its_top_to_the_next() {
        let bitcoin = crypto("BTC-USD");
        let mut held = Held::of(std::slice::from_ref(&bitcoin), &[]);
        held.run_at(NOW).await.unwrap();
        held.quote(&bitcoin, 2, NOW).await;

        held.use_case.publisher = Arc::new(Stuck);
        tokio::select! {
            biased;
            output = held.use_case.execute() => panic!("it was not cut short: {output:?}"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(held.ranked().await, [(bitcoin.id, 1)]);
        held.use_case.publisher = held.publisher.clone();
        held.run_at(NOW).await.unwrap();

        assert_eq!(held.published(), [vec![], vec![bitcoin.id]]);
    }

    #[tokio::test]
    async fn a_read_that_fails_leaves_the_last_ranking() {
        let bitcoin = crypto("BTC-USD");
        let held = Held::of(std::slice::from_ref(&bitcoin), &[]);
        held.quote(&bitcoin, 2, NOW).await;
        held.run_at(NOW).await.unwrap();
        let later = NOW + Duration::days(8);

        held.headlines.outage.set(true);
        assert_code(held.run_at(later).await, MarketsError::UNAVAILABLE);
        held.headlines.outage.set(false);
        held.markets.instruments.outage.set(true);
        assert_code(held.run_at(later).await, MarketsError::UNAVAILABLE);

        held.markets.instruments.outage.set(false);
        assert_eq!(held.ranked().await, [(bitcoin.id, 1)]);
    }
}
