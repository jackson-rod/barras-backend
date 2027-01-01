//! `KeepBars`: the hours and the Bogotá days as they grow, and every bar that is missing (BAR-34
//! plan R5, R6, S4, S6; BAR-56 plan R4, R5).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use barras_kernel::{Clock, InstrumentId};
use time::{Duration, OffsetDateTime};

use super::bars_report::{self, BarsReport};
use crate::domain::bar::Bar;
use crate::domain::bar_coverage::{BarCoverage, BarPage, StoredBars};
use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::domain::instrument::SourcedInstrument;
use crate::ports::{BarStore, MarketSource};

/// The hours each run reads of each pair: the last 2 Bogotá days hold 48 at most (R5).
const NEWEST_HOURS: u32 = 50;

/// The minute of the hour from which no old page is read: a run still going on at the next hour would
/// have the job pass over it, and that hour's own bars with it. A retry may start this late.
const LAST_MINUTES: Duration = Duration::minutes(50);

/// Writes the last 3 hours and the last 2 Bogotá days of each pair whose stored bars reach them, or
/// that has none; then brings what is missing after the bars of each pair; then goes on with the
/// first fill: the old minutes of every pair, then the old hours, then the old days, a page of each
/// pair in turn, so that none waits for another's years (BAR-56 plan R5).
///
/// A run dropped at any await leaves only whole pages, each next to the bars stored before it, so
/// that the next run sees what is still missing and goes on. A pair that fails stops no other, nor
/// its own other intervals.
pub struct KeepBars {
    pub source: Arc<dyn MarketSource>,
    pub bars: Arc<dyn BarStore>,
    pub clock: Arc<dyn Clock>,
    /// How many pages of the first fill a run writes at most: `OLD_PAGES`, but in a test. One that
    /// brings nothing does not count, so the pairs already whole take nothing from the others. It
    /// passes over as many at most whose bars are none it can keep.
    pub old_pages: u32,
}

impl KeepBars {
    /// Some 4 minutes of the job's 10 with the rest of a run, at the second or so that the source
    /// takes for a page, and still inside them when it takes two. The source itself allows far more:
    /// 10,000 requests in 10 minutes (BAR-56 plan R5).
    pub const OLD_PAGES: u32 = 150;

    pub async fn execute(
        &self,
        instruments: &[SourcedInstrument],
    ) -> Result<BarsReport, MarketsError> {
        let now = self.clock.now();
        let ids: Vec<InstrumentId> = instruments.iter().map(|instrument| instrument.id).collect();
        // Before any write: the newest bars, once written, would hide the gap before them.
        let coverage = self.bars.coverage(&ids, now).await?;
        let mut run = Run {
            source: &*self.source,
            bars: &*self.bars,
            clock: &*self.clock,
            now,
            stored: coverage
                .into_iter()
                .map(|covered| ((covered.instrument, covered.interval), covered.stored))
                .collect(),
            old_pages: self.old_pages,
            old_pages_skipped: self.old_pages,
            old_pages_until: now.truncate_to_hour() + LAST_MINUTES,
            report: BarsReport::default(),
        };
        for instrument in instruments {
            run.write_newest(instrument).await;
        }
        for instrument in instruments {
            for interval in BarInterval::ALL {
                run.mend(instrument, interval).await;
            }
        }
        for interval in BarInterval::ALL {
            run.fill_old(instruments, interval).await;
        }
        Ok(run.report)
    }
}

struct Run<'a> {
    source: &'a dyn MarketSource,
    bars: &'a dyn BarStore,
    clock: &'a dyn Clock,
    now: OffsetDateTime,
    stored: HashMap<(InstrumentId, BarInterval), StoredBars>,
    /// How many pages of the first fill the run may still write.
    old_pages: u32,
    /// How many it may still pass over, so that a source whose every answer is of no use does not
    /// keep it going to its deadline.
    old_pages_skipped: u32,
    /// An instant and no minute of the clock, which starts again at the next hour.
    old_pages_until: OffsetDateTime,
    report: BarsReport,
}

/// How a page ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filled {
    Written,
    /// The page lies in a hole of the source, or its bars were refused: the pair has older ones.
    Skipped,
    /// The source has no bar up to the page's end.
    Nothing,
    /// It could not be read or written. The pages after it wait for the next run: written now,
    /// they would leave a hole behind them.
    Stopped,
}

impl Run<'_> {
    /// Writes the newest bars of each interval, but for one whose stored bars end before them: next
    /// to the bar that was open when the last run stopped they would hide that it was never
    /// finished, so the pages of `mend` bring them, from that bar on.
    async fn write_newest(&mut self, instrument: &SourcedInstrument) {
        let page = BarPage {
            interval: BarInterval::Hour,
            end: BarInterval::Hour.newest_start(self.now),
            limit: NEWEST_HOURS,
        };
        let Some(read) = self.report.read(self.source, instrument, page).await else {
            return;
        };
        let mut newest = self.report.days(instrument, &read);
        newest.extend(read.bars);
        // The 50 hours touch a third day, whose first hours they lack: written, that part would
        // take the place of the whole day.
        newest.retain(|bar| {
            let interval = bar.interval();
            bar.starts_at() >= interval.oldest_rewritten(self.now)
                && !self.coverage(instrument, interval).is_behind(self.now)
        });
        self.save(instrument, newest).await;
    }

    /// What was stored before the run wrote anything.
    fn coverage(&self, instrument: &SourcedInstrument, interval: BarInterval) -> BarCoverage {
        BarCoverage {
            interval,
            stored: self.stored.get(&(instrument.id, interval)).copied(),
        }
    }

    /// Brings the bars missing after those stored, whatever the limit of the old ones.
    async fn mend(&mut self, instrument: &SourcedInstrument, interval: BarInterval) {
        let missing = self.coverage(instrument, interval).missing(self.now);
        for page in missing.newer {
            if self.fill(instrument, interval, page).await == Filled::Stopped {
                return;
            }
        }
    }

    /// Goes on with the first fill of an interval, a page of each pair in turn, until none has an
    /// older one or the run may read no more.
    async fn fill_old(&mut self, instruments: &[SourcedInstrument], interval: BarInterval) {
        let mut pairs: VecDeque<_> = instruments
            .iter()
            .map(|instrument| {
                let missing = self.coverage(instrument, interval).missing(self.now);
                (instrument, missing.older.into_iter())
            })
            .collect();
        while let Some((instrument, mut pages)) = pairs.pop_front() {
            let Some(page) = pages.next() else {
                continue;
            };
            if self.old_pages == 0 || self.clock.now() >= self.old_pages_until {
                return;
            }
            match self.fill(instrument, interval, page).await {
                Filled::Written => self.old_pages -= 1,
                Filled::Skipped if self.old_pages_skipped == 0 => continue,
                Filled::Skipped => self.old_pages_skipped -= 1,
                Filled::Nothing | Filled::Stopped => continue,
            }
            pairs.push_back((instrument, pages));
        }
    }

    async fn fill(
        &mut self,
        instrument: &SourcedInstrument,
        interval: BarInterval,
        page: BarPage,
    ) -> Filled {
        if self.report.is_missing(instrument) {
            return Filled::Stopped;
        }
        let Some(read) = self.report.read(self.source, instrument, page).await else {
            return Filled::Stopped;
        };
        if read.is_empty {
            return Filled::Nothing;
        }
        let bars = match interval {
            BarInterval::Minute | BarInterval::Hour => read.bars,
            BarInterval::Day => self.report.days(instrument, &read),
        };
        self.save(instrument, bars).await
    }

    async fn save(&mut self, instrument: &SourcedInstrument, bars: Vec<Bar>) -> Filled {
        if bars.is_empty() {
            return Filled::Skipped;
        }
        match self.bars.save(&bars_report::of(instrument, bars)).await {
            Ok(()) => Filled::Written,
            Err(error) => {
                self.report.fail(instrument, error);
                Filled::Stopped
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::pin::pin;
    use std::task::{Context, Waker};

    use barras_kernel::{AppError, FixedClock, bogota_date};
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar::InstrumentBar;
    use crate::domain::bogota_days::bogota_days;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::testing::{FakeBars, FakePair, FakeSource, sample, sample_bar, sourced};

    /// 10:07 in Bogotá: the day under way has 11 hours, so the 50 hours start on the 19th.
    const NOW: OffsetDateTime = datetime!(2026-12-21 15:07:30 UTC);
    const MINUTE: OffsetDateTime = datetime!(2026-12-21 15:06 UTC);
    const HOUR: OffsetDateTime = datetime!(2026-12-21 15:00 UTC);
    const TODAY: OffsetDateTime = datetime!(2026-12-21 05:00 UTC);
    /// Bogotá's midnight, more than 2 years before.
    const LONG_AGO: OffsetDateTime = datetime!(2023-01-01 05:00 UTC);

    struct Kept {
        source: Arc<FakeSource>,
        bars: Arc<FakeBars>,
        old_pages: u32,
    }

    impl Kept {
        fn with<'a>(pairs: impl IntoIterator<Item = (&'a str, FakePair)>) -> Self {
            Self {
                source: Arc::new(FakeSource::with(pairs)),
                bars: Arc::new(FakeBars::default()),
                old_pages: KeepBars::OLD_PAGES,
            }
        }

        /// The same bars, priced by another source.
        fn then<'a>(self, pairs: impl IntoIterator<Item = (&'a str, FakePair)>) -> Self {
            Self {
                source: Arc::new(FakeSource::with(pairs)),
                ..self
            }
        }

        fn keep_at(&self, now: OffsetDateTime) -> KeepBars {
            KeepBars {
                source: self.source.clone(),
                bars: self.bars.clone(),
                clock: Arc::new(FixedClock::new(now)),
                old_pages: self.old_pages,
            }
        }

        async fn run(&self, instruments: &[SourcedInstrument]) -> BarsReport {
            self.keep_at(NOW).execute(instruments).await.unwrap()
        }

        /// Stores the bars of an interval from one start to another.
        async fn store(
            &self,
            instrument: &SourcedInstrument,
            interval: BarInterval,
            (first, last): (OffsetDateTime, OffsetDateTime),
        ) {
            let bars: Vec<InstrumentBar> = starts(interval, first, last)
                .into_iter()
                .map(|start| InstrumentBar {
                    instrument: instrument.id,
                    bar: true_bar(interval, start),
                })
                .collect();
            self.bars.save(&bars).await.unwrap();
        }

        /// Stores every bar of the first fill of a pair listed `LONG_AGO`, so that nothing of it is
        /// missing.
        async fn fill(&self, instrument: &SourcedInstrument) {
            for interval in BarInterval::ALL {
                let newest = interval.newest_start(NOW);
                let oldest = interval.filled_from(NOW).max(LONG_AGO);
                self.store(instrument, interval, (oldest, newest)).await;
            }
        }

        fn starts_of(
            &self,
            instrument: &SourcedInstrument,
            interval: BarInterval,
        ) -> Vec<OffsetDateTime> {
            let bars = self.bars.of(instrument.id, interval);
            bars.iter().map(Bar::starts_at).collect()
        }

        /// The interval, the end and the limit of each request made, in order.
        fn pages(&self) -> Vec<(BarInterval, OffsetDateTime, u32)> {
            let requests = self.source.requests();
            requests
                .iter()
                .map(|(_, page)| (page.interval, page.end, page.limit))
                .collect()
        }
    }

    fn starts(
        interval: BarInterval,
        first: OffsetDateTime,
        last: OffsetDateTime,
    ) -> Vec<OffsetDateTime> {
        std::iter::successors(Some(first), |start| Some(*start + interval.duration()))
            .take_while(|start| *start <= last)
            .collect()
    }

    /// The bar the fake source's own bars make at `NOW`.
    fn true_bar(interval: BarInterval, start: OffsetDateTime) -> Bar {
        if interval != BarInterval::Day {
            return sample_bar(interval, start);
        }
        let last = (start + Duration::hours(23)).min(HOUR);
        let hours: Vec<Bar> = starts(BarInterval::Hour, start, last)
            .into_iter()
            .map(|hour| sample_bar(BarInterval::Hour, hour))
            .collect();
        bogota_days(&hours)[0].unwrap()
    }

    fn coin(symbol: &str) -> SourcedInstrument {
        sourced(&sample(symbol, symbol, Crypto))
    }

    fn since(listed_at: OffsetDateTime) -> FakePair {
        FakePair::listed_at(listed_at)
    }

    #[tokio::test]
    async fn a_run_with_nothing_missing_reads_50_hours_and_writes_3_hours_and_2_whole_days() {
        let bitcoin = coin("BTC-USD");
        let kept = Kept::with([("btcusd", since(LONG_AGO))]);
        kept.fill(&bitcoin).await;
        let filled = kept.bars.saves().len();

        let report = kept.run(std::slice::from_ref(&bitcoin)).await;

        // The second finds nothing before the pair's first day.
        let first = LONG_AGO - Duration::HOUR;
        assert_eq!(
            kept.pages(),
            [
                (BarInterval::Hour, HOUR, 50),
                (BarInterval::Hour, first, 960),
            ]
        );
        let saves = kept.bars.saves();
        assert_eq!(saves.len(), filled + 1);
        let mut written: Vec<Bar> = saves[filled].iter().map(|given| given.bar).collect();
        written.sort_by_key(|bar| (bar.interval(), bar.starts_at()));
        let expected = [
            (BarInterval::Hour, HOUR - Duration::hours(2)),
            (BarInterval::Hour, HOUR - Duration::HOUR),
            (BarInterval::Hour, HOUR),
            (BarInterval::Day, TODAY - Duration::DAY),
            (BarInterval::Day, TODAY),
        ];
        assert_eq!(
            written,
            expected.map(|(interval, start)| true_bar(interval, start))
        );
        assert!(report.failed.is_empty() && report.missing.is_empty());
        assert!(report.refused.is_empty());
    }

    #[tokio::test]
    async fn the_first_fill_brings_the_minutes_then_the_hours_then_the_days_a_page_of_each_pair_in_turn()
     {
        let instruments = [coin("BTC-USD"), coin("ETH-USD")];
        let kept = Kept::with([("btcusd", since(LONG_AGO)), ("ethusd", since(LONG_AGO))]);

        kept.run(&instruments).await;

        for instrument in &instruments {
            for interval in BarInterval::ALL {
                let newest = interval.newest_start(NOW);
                let oldest = interval.filled_from(NOW).max(LONG_AGO);
                let expected: Vec<Bar> = starts(interval, oldest, newest)
                    .into_iter()
                    .map(|start| true_bar(interval, start))
                    .collect();
                assert_eq!(kept.bars.of(instrument.id, interval), expected);
            }
        }
        let requests = kept.source.requests();
        let order: Vec<_> = requests[..8]
            .iter()
            .map(|(pair, page)| (pair.as_str(), page.interval, page.limit))
            .collect();
        assert_eq!(
            order,
            [
                ("btcusd", BarInterval::Hour, 50),
                ("ethusd", BarInterval::Hour, 50),
                ("btcusd", BarInterval::Minute, 1_000),
                ("ethusd", BarInterval::Minute, 1_000),
                ("btcusd", BarInterval::Hour, 1_000),
                ("ethusd", BarInterval::Hour, 1_000),
                ("btcusd", BarInterval::Hour, 1_000),
                ("ethusd", BarInterval::Hour, 1_000),
            ]
        );
        // 18 pages of hours of each, then 37 of its 1,451 days, and the empty one before them.
        let days = 4 + 2 * 18;
        assert_eq!(requests.len(), days + 2 * 38);
        let first_of_days = requests[days..days + 2].iter().map(|(_, page)| page.limit);
        assert!(first_of_days.eq([39 * 24 + 11; 2]));
    }

    #[tokio::test]
    async fn a_gap_behind_bars_the_feed_wrote_since_is_mended_the_oldest_page_first() {
        let bitcoin = coin("BTC-USD");
        let kept = Kept::with([("btcusd", since(LONG_AGO))]);
        for interval in [BarInterval::Hour, BarInterval::Day] {
            let newest = interval.newest_start(NOW);
            let span = (interval.filled_from(NOW).max(LONG_AGO), newest);
            kept.store(&bitcoin, interval, span).await;
        }
        // An outage of 1,500 minutes, after which the feed wrote its last 3.
        let before = MINUTE - Duration::minutes(1_503);
        let oldest = before - Duration::minutes(999);
        for span in [(oldest, before), (MINUTE - Duration::minutes(2), MINUTE)] {
            kept.store(&bitcoin, BarInterval::Minute, span).await;
        }

        kept.run(std::slice::from_ref(&bitcoin)).await;

        assert_eq!(
            kept.pages()[1..3],
            [
                (BarInterval::Minute, MINUTE - Duration::minutes(1_000), 504),
                (BarInterval::Minute, MINUTE, 1_000),
            ]
        );
        assert_eq!(
            kept.starts_of(&bitcoin, BarInterval::Minute),
            starts(BarInterval::Minute, oldest, MINUTE)
        );
    }

    #[tokio::test]
    async fn a_page_the_source_has_nothing_for_ends_the_older_ones_and_not_the_newer() {
        let bitcoin = coin("BTC-USD");
        // Listed 100 days ago: 3 pages of hours and 3 of days bring them, and the 4th of each is
        // empty.
        let listed = TODAY - Duration::days(100);
        let kept = Kept::with([("btcusd", since(listed))]);
        kept.run(std::slice::from_ref(&bitcoin)).await;
        assert_eq!(kept.pages().len(), 2 + 4 + 4);
        assert_eq!(
            kept.starts_of(&bitcoin, BarInterval::Day),
            starts(BarInterval::Day, listed, TODAY)
        );

        // The source lost its minutes up to an hour ago, and has the newest: the pages of the gap
        // that are empty do not hide the last one.
        let gap = (MINUTE - Duration::days(2), MINUTE - Duration::hours(1));
        let resumed = Kept::with([("btcusd", since(gap.1))]);
        let old = (gap.0 - Duration::minutes(999), gap.0);
        resumed.store(&bitcoin, BarInterval::Minute, old).await;
        resumed.run(std::slice::from_ref(&bitcoin)).await;
        let mut expected = starts(BarInterval::Minute, old.0, old.1);
        expected.extend(starts(BarInterval::Minute, gap.1, MINUTE));
        assert_eq!(resumed.starts_of(&bitcoin, BarInterval::Minute), expected);
    }

    #[tokio::test]
    async fn a_run_dropped_at_any_await_leaves_bars_the_next_run_completes() {
        // Each left a day, an hour or both as they were so far: the newest bars of this run come
        // right after them, with no hole between.
        for last_run in [
            TODAY - Duration::days(3) + Duration::hours(2),
            TODAY - Duration::days(2) + Duration::hours(2),
            HOUR - Duration::hours(3),
            HOUR - Duration::hours(3) + Duration::minutes(20),
        ] {
            assert_a_run_dropped_anywhere_is_completed(last_run).await;
        }
    }

    /// Drops a run at each of its awaits in turn, after one made whole at `last_run`, and holds what
    /// the next run leaves to what one run alone brings.
    async fn assert_a_run_dropped_anywhere_is_completed(last_run: OffsetDateTime) {
        let bitcoin = coin("BTC-USD");
        let instruments = std::slice::from_ref(&bitcoin);
        let listed = TODAY - Duration::days(90);
        let asked_at = |now| {
            let pair = FakePair {
                asked_at: Some(now),
                ..since(listed)
            };
            [("btcusd", pair)]
        };
        let whole = Kept::with(asked_at(NOW));
        whole.run(instruments).await;

        let mut awaits = 0;
        loop {
            let kept = Kept::with(asked_at(last_run));
            kept.keep_at(last_run).execute(instruments).await.unwrap();
            let kept = kept.then(asked_at(NOW));
            let is_done = {
                let keep = kept.keep_at(NOW);
                let mut run = pin!(keep.execute(instruments));
                let mut context = Context::from_waker(Waker::noop());
                (0..=awaits).any(|_| run.as_mut().poll(&mut context).is_ready())
            };
            kept.run(instruments).await;
            for interval in BarInterval::ALL {
                let stored = kept.bars.of(bitcoin.id, interval);
                let expected = whole.bars.of(bitcoin.id, interval);
                assert!(
                    stored.ends_with(&expected),
                    "{interval:?} after {awaits} awaits, last run at {last_run}"
                );
                let next_to_each_other = stored
                    .windows(2)
                    .all(|pair| pair[1].starts_at() - pair[0].starts_at() == interval.duration());
                assert!(next_to_each_other, "{interval:?} after {awaits} awaits");
            }
            if is_done {
                break;
            }
            awaits += 1;
        }
        assert!(awaits > 5, "{awaits}");
    }

    #[tokio::test]
    async fn a_pair_that_fails_stops_neither_the_others_nor_its_other_intervals() {
        let instruments = [coin("ADA-USD"), coin("BTC-USD")];
        let [ada, bitcoin] = &instruments;
        let failing = FakePair {
            fails: vec![BarInterval::Minute],
            ..since(LONG_AGO)
        };
        let kept = Kept::with([("adausd", failing), ("btcusd", since(LONG_AGO))]);

        let report = kept.run(&instruments).await;

        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].symbol, ada.symbol);
        assert_eq!(report.failed[0].error.code(), MarketsError::SOURCE_FAILED);
        assert!(kept.starts_of(ada, BarInterval::Minute).is_empty());
        assert_eq!(kept.starts_of(ada, BarInterval::Day)[0], LONG_AGO);
        assert_eq!(kept.starts_of(bitcoin, BarInterval::Minute).len(), 1_000);
    }

    #[tokio::test]
    async fn a_page_that_fails_keeps_the_pages_after_it_for_the_next_run() {
        let bitcoin = coin("BTC-USD");
        let instruments = std::slice::from_ref(&bitcoin);
        let kept = Kept::with([("btcusd", since(LONG_AGO))]);
        kept.bars.save_outage.set(true);

        let report = kept.run(instruments).await;

        // The newest bars, then one page of each interval.
        let codes: Vec<_> = report.failed.iter().map(|pair| pair.error.code()).collect();
        assert_eq!(codes, [MarketsError::UNAVAILABLE; 4]);
        assert_eq!(kept.pages().len(), 4);

        // The same of a gap: 1,500 minutes are two pages, and the first fails.
        kept.bars.save_outage.set(false);
        kept.fill(&bitcoin).await;
        let failing = FakePair {
            fails: vec![BarInterval::Minute],
            ..since(LONG_AGO)
        };
        let later = NOW + Duration::minutes(1_500);
        let kept = kept.then([("btcusd", failing)]);
        kept.keep_at(later).execute(instruments).await.unwrap();
        let minutes = kept
            .pages()
            .into_iter()
            .filter(|(interval, ..)| *interval == BarInterval::Minute);
        assert_eq!(minutes.count(), 1);
    }

    /// How many old pages of a pair a run wrote, of those it asked for: every one but the first 50
    /// hours and those that ended before the pair's listing.
    fn old_pages_of(kept: &Kept, pair: &str, listed: OffsetDateTime) -> usize {
        let requests = kept.source.requests();
        let old = requests.iter().filter(|(of, page)| {
            of.as_str() == pair && page.limit != NEWEST_HOURS && page.end >= listed
        });
        old.count()
    }

    #[tokio::test]
    async fn a_run_writes_its_limit_of_old_pages_after_the_newest_of_every_pair_and_the_next_goes_on()
     {
        let instruments = [coin("BTC-USD"), coin("ETH-USD")];
        let listed = |days| TODAY - Duration::days(days);
        let pairs = || [("btcusd", since(listed(90))), ("ethusd", since(listed(50)))];
        let mut kept = Kept::with(pairs());
        kept.old_pages = 3;
        let mut written = Vec::new();
        // The minutes, 3 and 2 pages of hours, and 3 and 2 of days: 12 in all.
        for _ in 0..5 {
            kept = kept.then(pairs());
            kept.run(&instruments).await;
            let asked = kept.pages();
            assert_eq!(asked[..2], [(BarInterval::Hour, HOUR, 50); 2]);
            written.push(
                old_pages_of(&kept, "btcusd", listed(90))
                    + old_pages_of(&kept, "ethusd", listed(50)),
            );
        }
        assert_eq!(written, [3, 3, 3, 3, 0]);

        let whole = Kept::with(pairs());
        whole.run(&instruments).await;
        for instrument in &instruments {
            for interval in BarInterval::ALL {
                let stored = kept.bars.of(instrument.id, interval);
                assert_eq!(stored, whole.bars.of(instrument.id, interval));
            }
        }
    }

    #[tokio::test]
    async fn the_young_pairs_already_whole_take_nothing_from_the_limit_of_an_old_one() {
        let young: Vec<_> = (0..30).map(|n| coin(&format!("A{n}-USD"))).collect();
        let old = coin("BTC-USD");
        let mut instruments = young.clone();
        instruments.push(old.clone());
        let names: Vec<_> = (0..30).map(|n| format!("a{n}usd")).collect();
        let pairs = || {
            let young = names.iter().map(|name| (name.as_str(), since(TODAY)));
            young.chain([("btcusd", since(LONG_AGO))])
        };
        let mut kept = Kept::with(pairs());
        kept.run(&young).await;
        kept.old_pages = 4;

        let mut oldest = NOW;
        for _ in 0..15 {
            kept = kept.then(pairs());
            kept.run(&instruments).await;
            // Its minutes, 18 pages of hours and 37 of days: 56 are 14 runs.
            let written = old_pages_of(&kept, "btcusd", LONG_AGO);
            let first = kept.starts_of(&old, BarInterval::Day)[0];
            assert!(written == 4 || (written, oldest) == (0, LONG_AGO));
            oldest = first;
        }
        assert_eq!(oldest, LONG_AGO);
        let hours = kept.starts_of(&old, BarInterval::Hour);
        assert_eq!(hours[0], BarInterval::Hour.filled_from(NOW));
    }

    #[tokio::test]
    async fn a_page_over_a_hole_of_the_source_takes_nothing_from_the_limit() {
        let bitcoin = coin("BTC-USD");
        let instruments = std::slice::from_ref(&bitcoin);
        // The source lost the 81 days before the last 40, so two pages of days bring nothing:
        // counted, they would be asked for by every run and passed by none.
        let hole = (
            TODAY - Duration::days(120),
            TODAY - Duration::days(39) - Duration::HOUR,
        );
        let holed = FakePair {
            lacks: starts(BarInterval::Hour, hole.0, hole.1),
            ..since(TODAY - Duration::days(200))
        };
        let mut kept = Kept::with([("btcusd", holed.clone())]);
        kept.old_pages = 2;
        for _ in 0..12 {
            kept = kept.then([("btcusd", holed.clone())]);
            kept.run(instruments).await;
        }
        let days = kept.starts_of(&bitcoin, BarInterval::Day);
        assert_eq!(days[0], TODAY - Duration::days(200));
    }

    #[tokio::test]
    async fn no_old_page_is_read_in_the_last_10_minutes_of_the_hour() {
        let bitcoin = coin("BTC-USD");
        let instruments = std::slice::from_ref(&bitcoin);
        for (now, asked) in [
            (datetime!(2026-12-21 15:49:59 UTC), 2 + 3 + 3),
            (datetime!(2026-12-21 15:50 UTC), 1),
        ] {
            let kept = Kept::with([("btcusd", since(TODAY - Duration::days(50)))]);
            kept.keep_at(now).execute(instruments).await.unwrap();
            assert_eq!(kept.pages().len(), asked, "{now}");
            assert_eq!(
                kept.starts_of(&bitcoin, BarInterval::Hour).last(),
                Some(&HOUR)
            );
        }
    }

    #[tokio::test]
    async fn no_old_page_is_read_once_a_run_reaches_the_last_10_minutes_or_the_next_hour() {
        let bitcoin = coin("BTC-USD");
        let instruments = std::slice::from_ref(&bitcoin);
        // The first is moved on among its old pages, the second at its newest bars.
        for (start, asked_before) in [
            (datetime!(2026-12-21 15:49 UTC), 3),
            (datetime!(2026-12-21 15:59:30 UTC), 1),
        ] {
            let kept = Kept::with([("btcusd", since(TODAY - Duration::days(400)))]);
            let clock = Arc::new(FixedClock::new(start));
            let keep = KeepBars {
                clock: clock.clone(),
                ..kept.keep_at(start)
            };
            let mut run = pin!(keep.execute(instruments));
            let mut context = Context::from_waker(Waker::noop());
            while kept.pages().len() < asked_before {
                assert!(run.as_mut().poll(&mut context).is_pending());
            }
            clock.advance(Duration::minutes(1));
            run.await.unwrap();
            assert_eq!(kept.pages().len(), asked_before, "{start}");
        }
    }

    #[tokio::test]
    async fn a_pair_whose_every_old_hour_is_refused_is_left_at_the_limit_and_holds_up_no_other() {
        let [broken, good] = [coin("XRP-USD"), coin("BTC-USD")];
        let listed = TODAY - Duration::days(700);
        let refused = FakePair {
            refuses: starts(BarInterval::Hour, listed, HOUR),
            ..since(listed)
        };
        let whole = since(TODAY - Duration::days(50));
        let mut kept = Kept::with([("xrpusd", refused), ("btcusd", whole)]);
        // The minutes of both, and 2 pages of hours and 2 of days of the good one.
        kept.old_pages = 6;
        kept.run(&[broken, good.clone()]).await;
        let days = kept.starts_of(&good, BarInterval::Day);
        assert_eq!(days[0], TODAY - Duration::days(50));
        let asked = kept.source.requests();
        let of_the_broken = asked.iter().filter(|(pair, _)| pair == "xrpusd").count();
        // Its newest bars, its minutes, 6 of its 18 pages of hours and the one past the limit, and
        // 1 of days.
        assert_eq!(of_the_broken, 1 + 1 + 7 + 1);
    }

    #[tokio::test]
    async fn the_first_day_of_a_pair_is_built_from_the_hours_it_has() {
        let bitcoin = coin("BTC-USD");
        // As Bitstamp's first pair: 07:00 of a day in Bogotá, which leaves it 17 hours.
        let listed = datetime!(2011-08-18 12:00 UTC);
        let mut kept = Kept::with([("btcusd", since(listed))]);
        // Its whole history in one run: the minutes, and 18 and 141 pages of hours and of days.
        kept.old_pages = 160;
        kept.run(std::slice::from_ref(&bitcoin)).await;
        let days = kept.bars.of(bitcoin.id, BarInterval::Day);
        assert_eq!(days[0].starts_at(), datetime!(2011-08-18 05:00 UTC));
        assert_eq!(days[0].figures().volume.decimal(), 17.into());
        assert_eq!(days[1].figures().volume.decimal(), 24.into());
        assert_eq!(days[0].figures().open.decimal(), 13.into());
        assert_eq!(days.len(), 5_605);
    }

    #[tokio::test]
    async fn a_pair_the_source_no_longer_knows_is_asked_for_once_and_is_no_failure() {
        let instruments = [coin("ADA-USD"), coin("BTC-USD")];
        let kept = Kept::with([("btcusd", since(TODAY))]);

        let report = kept.run(&instruments).await;

        assert_eq!(report.missing, [instruments[0].symbol.clone()]);
        assert!(report.failed.is_empty());
        let asked = kept.source.requests();
        let of_ada = asked.iter().filter(|(pair, _)| pair == "adausd");
        assert_eq!(of_ada.count(), 1);
        assert_eq!(kept.starts_of(&instruments[1], BarInterval::Day), [TODAY]);
    }

    #[tokio::test]
    async fn a_refused_hour_takes_its_day_with_it_and_a_stored_day_stays() {
        let bitcoin = coin("BTC-USD");
        let refused_at = TODAY - Duration::hours(3);
        let refusing = FakePair {
            refuses: vec![refused_at],
            ..since(LONG_AGO)
        };
        let kept = Kept::with([("btcusd", refusing)]);
        kept.fill(&bitcoin).await;

        let report = kept.run(std::slice::from_ref(&bitcoin)).await;

        assert_eq!(report.refused, std::slice::from_ref(&bitcoin.symbol));
        let days = kept.bars.of(bitcoin.id, BarInterval::Day);
        let yesterday = days[days.len() - 2];
        assert_eq!(bogota_date(yesterday.starts_at()), bogota_date(refused_at));
        assert_eq!(yesterday, true_bar(BarInterval::Day, yesterday.starts_at()));
    }

    #[tokio::test]
    async fn nothing_is_asked_of_the_source_when_the_coverage_cannot_be_read() {
        let kept = Kept::with([("btcusd", since(LONG_AGO))]);
        kept.bars.outage.set(true);
        let result = kept.keep_at(NOW).execute(&[coin("BTC-USD")]).await;
        assert_code(result, MarketsError::UNAVAILABLE);
        assert_eq!(kept.pages(), []);
    }
}
