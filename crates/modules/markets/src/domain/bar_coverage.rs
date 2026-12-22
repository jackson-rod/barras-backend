//! `BarCoverage`: which of an instrument's bars are missing, and the pages of the source that
//! bring them (BAR-34 plan R6, S2).

use time::{Duration, OffsetDateTime};

use super::bar_interval::BarInterval;

/// The bars of an interval that an instrument has at least, once filled.
pub const FILLED: u32 = 1_000;

/// What is stored of an instrument's bars of an interval, and what its source is known to lack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarCoverage {
    pub interval: BarInterval,
    /// None when no bar is stored.
    pub stored: Option<StoredBars>,
    /// Whether the source has answered an empty page of `MissingPages::older`: the pair was not
    /// listed before, so nothing older is asked for again. No table keeps it.
    pub source_has_no_older: bool,
}

/// How many bars are stored, counted up to `FILLED`, since no decision needs more; the start of the
/// oldest; and that of the newest, or of the last before the oldest recent hole when there is one, so
/// that what lies after the hole hides it from no run (R6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredBars {
    pub count: u32,
    pub oldest: OffsetDateTime,
    pub newest: OffsetDateTime,
}

/// The pages to read, each to be written before the next is read. The two lists are in the order
/// that keeps the stored bars in one run, so that a job cut between two pages leaves a gap its
/// next run still sees.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissingPages {
    /// From the newest stored bar, read again since it may be partial, to now: the oldest first.
    pub newer: Vec<BarPage>,
    /// Before the oldest stored bar, or from now when none is: the newest first. An empty answer
    /// ends them, and is `BarCoverage::source_has_no_older`.
    pub older: Vec<BarPage>,
}

/// A page of the source's bars: `limit` of them, the last one starting at `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarPage {
    /// The interval to ask for: an hour for the days, which are built from hours.
    pub interval: BarInterval,
    pub end: OffsetDateTime,
    pub limit: u32,
}

impl BarPage {
    /// When the page's first bar starts.
    pub fn start(&self) -> OffsetDateTime {
        self.end - self.interval.duration() * self.limit.saturating_sub(1)
    }
}

impl BarCoverage {
    pub fn missing(&self, now: OffsetDateTime) -> MissingPages {
        let step = self.interval.duration();
        let due = self.interval.newest_start(now);
        let Some(stored) = self.stored else {
            return MissingPages {
                newer: Vec::new(),
                older: self.older(due, FILLED, now),
            };
        };
        // A bar the regular writes still write again needs no page.
        let is_behind = stored.newest < self.interval.oldest_rewritten(now);
        let mut newer = Vec::new();
        let mut count = stored.count;
        if is_behind {
            newer = self.pages(stored.newest, due, now);
            newer.reverse();
            count = count.saturating_add(steps(stored.newest, due, step));
        }
        MissingPages {
            newer,
            older: self.older(stored.oldest - step, FILLED.saturating_sub(count), now),
        }
    }

    /// The pages of `count` bars, the last one starting at `last`.
    fn older(&self, last: OffsetDateTime, count: u32, now: OffsetDateTime) -> Vec<BarPage> {
        if self.source_has_no_older || count == 0 {
            return Vec::new();
        }
        self.pages(last - self.interval.duration() * (count - 1), last, now)
    }

    /// The pages from the bar that starts at `first` to the one that starts at `last`, the newest
    /// first, without the bars too old to be kept.
    fn pages(
        &self,
        first: OffsetDateTime,
        last: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Vec<BarPage> {
        let step = self.interval.duration();
        let first = self
            .interval
            .oldest_kept(now)
            .map_or(first, |oldest| first.max(oldest));
        let mut pages = Vec::new();
        let mut end = last;
        while end >= first {
            let start = first.max(end - step * (self.bars_a_page() - 1));
            pages.push(self.page(start, end, now));
            end = start - step;
        }
        pages
    }

    /// 1,000 bars, the most the source answers; for the days, the 960 hours of 40 whole days, so
    /// that no day is split between two pages.
    fn bars_a_page(&self) -> u32 {
        match self.interval {
            BarInterval::Minute | BarInterval::Hour => 1_000,
            BarInterval::Day => 40,
        }
    }

    fn page(&self, start: OffsetDateTime, end: OffsetDateTime, now: OffsetDateTime) -> BarPage {
        let (interval, end) = match self.interval {
            BarInterval::Minute | BarInterval::Hour => (self.interval, end),
            // Today's last hour is still to come, and the source is asked for none of the future.
            BarInterval::Day => (
                BarInterval::Hour,
                (end + Duration::hours(23)).min(BarInterval::Hour.newest_start(now)),
            ),
        };
        BarPage {
            interval,
            end,
            limit: steps(start, end, interval.duration()) + 1,
        }
    }
}

/// How many whole steps go from one start to a later one; none when it is not later.
fn steps(from: OffsetDateTime, to: OffsetDateTime, step: Duration) -> u32 {
    u32::try_from((to - from).whole_seconds() / step.whole_seconds()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    /// 10:07 in Bogotá: the last minute closed is 15:06, and the day under way has 11 hours.
    const NOW: OffsetDateTime = datetime!(2026-12-21 15:07:30 UTC);
    const TODAY: OffsetDateTime = datetime!(2026-12-21 05:00 UTC);

    /// The coverage of `count` bars, the newest `behind` steps before the newest due.
    fn covered(interval: BarInterval, count: u32, behind: u32) -> BarCoverage {
        let newest = interval.newest_start(NOW) - interval.duration() * behind;
        BarCoverage {
            interval,
            stored: Some(StoredBars {
                count,
                oldest: newest - interval.duration() * (count - 1),
                newest,
            }),
            source_has_no_older: false,
        }
    }

    fn empty(interval: BarInterval) -> BarCoverage {
        BarCoverage {
            interval,
            stored: None,
            source_has_no_older: false,
        }
    }

    fn page(interval: BarInterval, end: OffsetDateTime, limit: u32) -> BarPage {
        BarPage {
            interval,
            end,
            limit,
        }
    }

    #[test]
    fn the_first_fill_of_the_minutes_and_of_the_hours_is_a_page_of_1000_from_now() {
        for (interval, end) in [
            (BarInterval::Minute, datetime!(2026-12-21 15:06 UTC)),
            (BarInterval::Hour, datetime!(2026-12-21 15:00 UTC)),
        ] {
            let missing = empty(interval).missing(NOW);
            assert_eq!(missing.older, [page(interval, end, 1_000)]);
            assert_eq!(missing.newer, []);
        }
    }

    #[test]
    fn the_first_fill_of_the_days_is_25_pages_of_hours_each_ending_with_a_bogota_day() {
        let older = empty(BarInterval::Day).missing(NOW).older;
        assert_eq!(older.len(), 25);
        // 39 whole days, and today's 11 hours so far.
        let current_hour = datetime!(2026-12-21 15:00 UTC);
        assert_eq!(
            older[0],
            page(BarInterval::Hour, current_hour, 39 * 24 + 11)
        );
        for (index, read) in (1_u32..).zip(&older[1..]) {
            let end = datetime!(2026-12-21 04:00 UTC)
                - Duration::days(39)
                - Duration::days(40) * (index - 1);
            assert_eq!(*read, page(BarInterval::Hour, end, 960));
        }
    }

    #[test]
    fn a_page_starts_as_many_bars_back_as_it_has() {
        let end = datetime!(2026-12-21 04:00 UTC);
        let start = |limit| page(BarInterval::Hour, end, limit).start();
        assert_eq!((start(1), start(24)), (end, end - Duration::hours(23)));
    }

    #[test]
    fn a_page_of_days_that_ends_yesterday_is_whole() {
        let one_day_short = covered(BarInterval::Day, 999, 0).missing(NOW);
        let end = TODAY - Duration::days(998) - Duration::HOUR;
        assert_eq!(one_day_short.older, [page(BarInterval::Hour, end, 24)]);
    }

    #[test]
    fn nothing_is_missing_while_the_regular_writes_reach_the_newest_bar() {
        for (interval, reached) in [
            (BarInterval::Minute, 2),
            (BarInterval::Hour, 2),
            (BarInterval::Day, 1),
        ] {
            let missing = covered(interval, 1_000, reached).missing(NOW);
            assert_eq!(missing, MissingPages::default(), "{interval:?}");
            let missing = covered(interval, 1_000, reached + 1).missing(NOW);
            assert_eq!((missing.newer.len(), missing.older.len()), (1, 0));
        }
    }

    #[test]
    fn a_gap_is_read_from_the_newest_stored_bar_the_oldest_page_first() {
        let end = datetime!(2026-12-21 15:00 UTC);
        let missing = covered(BarInterval::Hour, 1_000, 1_000).missing(NOW);
        let pages = [
            page(BarInterval::Hour, end - Duration::hours(1_000), 1),
            page(BarInterval::Hour, end, 1_000),
        ];
        assert_eq!(missing.newer, pages);
        let days = covered(BarInterval::Day, 1_000, 2).missing(NOW).newer;
        assert_eq!(days, [page(BarInterval::Hour, end, 2 * 24 + 11)]);
    }

    #[test]
    fn the_minutes_are_read_back_30_days_and_no_further() {
        let newest = datetime!(2026-12-21 15:06 UTC);
        let month = 30 * 24 * 60;
        let newer = covered(BarInterval::Minute, 5, month + 7)
            .missing(NOW)
            .newer;
        assert_eq!(newer.len(), 44);
        // 43,201 minutes, both ends included, of which the oldest page has the 201 left over.
        let oldest = page(BarInterval::Minute, newest - Duration::minutes(43_000), 201);
        assert_eq!(newer[0], oldest);
        assert_eq!(newer[43], page(BarInterval::Minute, newest, 1_000));
    }

    #[test]
    fn an_instrument_with_too_few_bars_gets_those_before_its_oldest() {
        let missing = covered(BarInterval::Hour, 3, 0).missing(NOW);
        let end = datetime!(2026-12-21 12:00 UTC);
        assert_eq!(missing.older, [page(BarInterval::Hour, end, 997)]);
        assert_eq!(missing.newer, []);
    }

    #[test]
    fn the_bars_of_a_gap_count_among_the_1000() {
        let older = |behind| {
            covered(BarInterval::Hour, 900, behind)
                .missing(NOW)
                .older
                .iter()
                .map(|page| page.limit)
                .collect::<Vec<_>>()
        };
        assert_eq!(older(0), [100]);
        assert_eq!(older(99), [1]);
        assert_eq!(older(100), []);
    }

    #[test]
    fn no_minute_before_the_30_days_is_asked_for_to_make_1000() {
        let month = 30 * 24 * 60;
        let newest = BarInterval::Minute.newest_start(NOW);
        let coverage = BarCoverage {
            interval: BarInterval::Minute,
            stored: Some(StoredBars {
                count: 10,
                oldest: newest - Duration::MINUTE * (month - 1),
                newest,
            }),
            source_has_no_older: false,
        };
        let last_kept = page(BarInterval::Minute, newest - Duration::days(30), 1);
        assert_eq!(coverage.missing(NOW).older, [last_kept]);
    }

    #[test]
    fn once_the_source_has_none_older_only_a_gap_is_read() {
        for interval in BarInterval::ALL {
            let known = |coverage: BarCoverage| BarCoverage {
                source_has_no_older: true,
                ..coverage
            };
            let nothing = MissingPages::default();
            assert_eq!(known(empty(interval)).missing(NOW), nothing);
            assert_eq!(known(covered(interval, 5, 0)).missing(NOW), nothing);
            let behind = known(covered(interval, 5, 9)).missing(NOW);
            assert_eq!((behind.newer.len(), behind.older.len()), (1, 0));
        }
    }
}
