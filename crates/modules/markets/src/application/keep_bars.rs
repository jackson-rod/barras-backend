//! `KeepBars`: the hours and the Bogotá days as they grow, and every bar that is missing (BAR-34
//! plan R5, R6, S4, S6).

use std::collections::HashMap;
use std::sync::Arc;

use barras_kernel::{Clock, InstrumentId};
use time::OffsetDateTime;

use super::bars_report::{self, BarsReport};
use crate::domain::bar::Bar;
use crate::domain::bar_coverage::{BarCoverage, BarPage, StoredBars};
use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::domain::instrument::SourcedInstrument;
use crate::ports::{BarStore, MarketSource};

/// The hours each run reads of each pair: the last 2 Bogotá days hold 48 at most (R5).
const NEWEST_HOURS: u32 = 50;

/// Writes the last 3 hours and the last 2 Bogotá days of each pair whose stored bars reach them, or
/// that has none, then mends what is missing: the minutes and the hours of every pair, in the order
/// given, then the days of every pair.
///
/// A run dropped at any await leaves only whole pages, each next to the bars stored before it, so
/// that the next run sees what is still missing and goes on. A pair that fails stops no other, nor
/// its own other intervals.
pub struct KeepBars {
    pub source: Arc<dyn MarketSource>,
    pub bars: Arc<dyn BarStore>,
    pub clock: Arc<dyn Clock>,
}

impl KeepBars {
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
            now,
            stored: coverage
                .into_iter()
                .map(|covered| ((covered.instrument, covered.interval), covered.stored))
                .collect(),
            report: BarsReport::default(),
        };
        for instrument in instruments {
            run.write_newest(instrument).await;
        }
        for instrument in instruments {
            run.mend(instrument, BarInterval::Minute).await;
            run.mend(instrument, BarInterval::Hour).await;
        }
        for instrument in instruments {
            run.mend(instrument, BarInterval::Day).await;
        }
        Ok(run.report)
    }
}

struct Run<'a> {
    source: &'a dyn MarketSource,
    bars: &'a dyn BarStore,
    now: OffsetDateTime,
    stored: HashMap<(InstrumentId, BarInterval), StoredBars>,
    report: BarsReport,
}

/// How a page ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filled {
    Written,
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

    async fn mend(&mut self, instrument: &SourcedInstrument, interval: BarInterval) {
        let missing = self.coverage(instrument, interval).missing(self.now);
        for page in missing.newer {
            if self.fill(instrument, interval, page).await == Filled::Stopped {
                return;
            }
        }
        for page in missing.older {
            if self.fill(instrument, interval, page).await != Filled::Written {
                return;
            }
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
            return Filled::Written;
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
    use time::Duration;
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
    /// More than 1,000 days before.
    const LONG_AGO: OffsetDateTime = datetime!(2020-01-01 00:00 UTC);

    struct Kept {
        source: Arc<FakeSource>,
        bars: Arc<FakeBars>,
    }

    impl Kept {
        fn with<'a>(pairs: impl IntoIterator<Item = (&'a str, FakePair)>) -> Self {
            Self {
                source: Arc::new(FakeSource::with(pairs)),
                bars: Arc::new(FakeBars::default()),
            }
        }

        /// The same bars, priced by another source.
        fn then<'a>(self, pairs: impl IntoIterator<Item = (&'a str, FakePair)>) -> Self {
            Self {
                source: Arc::new(FakeSource::with(pairs)),
                bars: self.bars,
            }
        }

        fn keep_at(&self, now: OffsetDateTime) -> KeepBars {
            KeepBars {
                source: self.source.clone(),
                bars: self.bars.clone(),
                clock: Arc::new(FixedClock::new(now)),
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

        /// Stores 1,000 bars of each interval up to the newest, so that nothing is missing.
        async fn fill(&self, instrument: &SourcedInstrument) {
            for interval in BarInterval::ALL {
                let newest = interval.newest_start(NOW);
                let oldest = newest - interval.duration() * 999;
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

        assert_eq!(kept.pages(), [(BarInterval::Hour, HOUR, 50)]);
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
    async fn the_first_fill_brings_every_pair_its_minutes_and_hours_before_any_day() {
        let instruments = [coin("BTC-USD"), coin("ETH-USD")];
        let kept = Kept::with([("btcusd", since(LONG_AGO)), ("ethusd", since(LONG_AGO))]);

        kept.run(&instruments).await;

        for instrument in &instruments {
            for interval in BarInterval::ALL {
                let newest = interval.newest_start(NOW);
                let oldest = newest - interval.duration() * 999;
                let expected: Vec<Bar> = starts(interval, oldest, newest)
                    .into_iter()
                    .map(|start| true_bar(interval, start))
                    .collect();
                assert_eq!(kept.bars.of(instrument.id, interval), expected);
            }
        }
        let requests = kept.source.requests();
        let order: Vec<_> = requests[..7]
            .iter()
            .map(|(pair, page)| (pair.as_str(), page.interval, page.limit))
            .collect();
        assert_eq!(
            order,
            [
                ("btcusd", BarInterval::Hour, 50),
                ("ethusd", BarInterval::Hour, 50),
                ("btcusd", BarInterval::Minute, 1_000),
                ("btcusd", BarInterval::Hour, 1_000),
                ("ethusd", BarInterval::Minute, 1_000),
                ("ethusd", BarInterval::Hour, 1_000),
                ("btcusd", BarInterval::Hour, 39 * 24 + 11),
            ]
        );
        assert_eq!(requests.len(), 6 + 2 * 25);
        assert_eq!(requests[31].0, "ethusd");
    }

    #[tokio::test]
    async fn a_gap_behind_bars_the_feed_wrote_since_is_mended_the_oldest_page_first() {
        let bitcoin = coin("BTC-USD");
        let kept = Kept::with([("btcusd", since(LONG_AGO))]);
        for interval in [BarInterval::Hour, BarInterval::Day] {
            let newest = interval.newest_start(NOW);
            let span = (newest - interval.duration() * 999, newest);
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
            kept.pages()[1..],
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
        // Listed 100 days ago: 3 pages of days bring them, and the 4th is empty.
        let listed = TODAY - Duration::days(100);
        let kept = Kept::with([("btcusd", since(listed))]);
        kept.run(std::slice::from_ref(&bitcoin)).await;
        assert_eq!(kept.pages().len(), 3 + 4);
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
        assert_eq!(kept.starts_of(ada, BarInterval::Day).len(), 1_000);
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
        let yesterday = kept.bars.of(bitcoin.id, BarInterval::Day)[998];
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
