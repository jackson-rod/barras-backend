//! `BarCoverage`: which of an instrument's bars are missing, and the pages of the source that
//! bring them (BAR-34 plan R6, S2).

use time::{Duration, OffsetDateTime};

use super::bar_interval::BarInterval;

/// What is stored of an instrument's bars of an interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarCoverage {
    pub interval: BarInterval,
    /// None when no bar is stored.
    pub stored: Option<StoredBars>,
}

/// The start of the oldest bar stored; and that of the newest, or of the last before the oldest recent
/// hole when there is one, so that what lies after the hole hides it from no run (R6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredBars {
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
    /// From the oldest stored bar, or from now when none is, back to where the first fill begins:
    /// the newest first. An empty answer ends them for the run: the pair was not listed before
    /// (BAR-56 plan R4).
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

    /// Whether `start` is whole intervals away from the page's end, as each of its starts is.
    pub fn is_in_step(&self, start: OffsetDateTime) -> bool {
        (self.end - start).whole_nanoseconds() % self.interval.duration().whole_nanoseconds() == 0
    }
}

impl BarCoverage {
    /// Whether the stored bars end before the ones the regular writes still write again: the last
    /// of them may be partial, and only `MissingPages::newer` reads it again.
    pub fn is_behind(&self, now: OffsetDateTime) -> bool {
        self.stored
            .is_some_and(|stored| stored.newest < self.interval.oldest_rewritten(now))
    }

    pub fn missing(&self, now: OffsetDateTime) -> MissingPages {
        let due = self.interval.newest_start(now);
        let mut newer = Vec::new();
        let mut last_missing = due;
        if let Some(stored) = self.stored {
            last_missing = stored.oldest - self.interval.duration();
            if self.is_behind(now) {
                newer = self.pages(stored.newest, due, now);
                newer.reverse();
            }
        }
        let older = self.pages(self.interval.filled_from(now), last_missing, now);
        MissingPages { newer, older }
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
                oldest: newest - interval.duration() * (count - 1),
                newest,
            }),
        }
    }

    fn empty(interval: BarInterval) -> BarCoverage {
        BarCoverage {
            interval,
            stored: None,
        }
    }

    fn page(interval: BarInterval, end: OffsetDateTime, limit: u32) -> BarPage {
        BarPage {
            interval,
            end,
            limit,
        }
    }

    /// The coverage of every bar of the first fill up to the newest due.
    fn filled(interval: BarInterval) -> BarCoverage {
        BarCoverage {
            interval,
            stored: Some(StoredBars {
                oldest: interval.filled_from(NOW),
                newest: interval.newest_start(NOW),
            }),
        }
    }

    #[test]
    fn the_first_fill_of_the_minutes_is_1000_and_that_of_the_hours_their_2_years() {
        let minutes = empty(BarInterval::Minute).missing(NOW);
        let end = datetime!(2026-12-21 15:06 UTC);
        assert_eq!(minutes.older, [page(BarInterval::Minute, end, 1_000)]);
        assert_eq!(minutes.newer, []);

        // 730 days and the hour under way: 17,521.
        let hours = empty(BarInterval::Hour).missing(NOW).older;
        let end = datetime!(2026-12-21 15:00 UTC);
        assert_eq!(hours.len(), 18);
        for (index, read) in (0_i32..).zip(&hours[..17]) {
            let end = end - Duration::hours(1_000) * index;
            assert_eq!(*read, page(BarInterval::Hour, end, 1_000));
        }
        let last = page(BarInterval::Hour, end - Duration::hours(17_000), 521);
        assert_eq!(hours[17], last);
        assert_eq!(last.start(), datetime!(2024-12-21 15:00 UTC));
    }

    #[test]
    fn the_first_fill_of_the_days_is_pages_of_hours_each_of_whole_bogota_days_back_to_2011() {
        let older = empty(BarInterval::Day).missing(NOW).older;
        // 5,622 days, today's among them.
        assert_eq!(older.len(), 141);
        // 39 whole days, and today's 11 hours so far.
        let current_hour = datetime!(2026-12-21 15:00 UTC);
        assert_eq!(
            older[0],
            page(BarInterval::Hour, current_hour, 39 * 24 + 11)
        );
        for (index, read) in (1_u32..).zip(&older[1..140]) {
            let end = datetime!(2026-12-21 04:00 UTC)
                - Duration::days(39)
                - Duration::days(40) * (index - 1);
            assert_eq!(*read, page(BarInterval::Hour, end, 960));
        }
        assert_eq!(older[140].start(), datetime!(2011-08-01 05:00 UTC));
        assert_eq!(older[140].limit, 22 * 24);
    }

    #[test]
    fn a_page_starts_as_many_bars_back_as_it_has() {
        let end = datetime!(2026-12-21 04:00 UTC);
        let start = |limit| page(BarInterval::Hour, end, limit).start();
        assert_eq!((start(1), start(24)), (end, end - Duration::hours(23)));
    }

    #[test]
    fn a_start_between_two_of_a_page_is_out_of_step() {
        let end = datetime!(2026-12-21 04:00 UTC);
        let in_step = |ago| page(BarInterval::Hour, end, 3).is_in_step(end - ago);
        assert!(in_step(Duration::ZERO) && in_step(Duration::hours(2)));
        assert!(!in_step(Duration::minutes(30)) && !in_step(Duration::NANOSECOND));
    }

    #[test]
    fn a_page_of_days_that_ends_yesterday_is_whole() {
        let mut one_day_short = filled(BarInterval::Day);
        let first = datetime!(2011-08-02 05:00 UTC);
        if let Some(stored) = &mut one_day_short.stored {
            stored.oldest = first;
        }
        let end = first - Duration::HOUR;
        let older = one_day_short.missing(NOW).older;
        assert_eq!(older, [page(BarInterval::Hour, end, 24)]);
    }

    #[test]
    fn nothing_is_missing_while_the_regular_writes_reach_the_newest_bar() {
        for (interval, reached) in [
            (BarInterval::Minute, 2),
            (BarInterval::Hour, 2),
            (BarInterval::Day, 1),
        ] {
            let behind = |steps| {
                let mut coverage = filled(interval);
                if let Some(stored) = &mut coverage.stored {
                    stored.newest -= interval.duration() * steps;
                }
                coverage.missing(NOW)
            };
            assert_eq!(behind(reached), MissingPages::default(), "{interval:?}");
            let missing = behind(reached + 1);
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
    fn what_is_before_the_oldest_is_brought_back_to_where_the_first_fill_begins() {
        // However many they are, and whether or not a gap follows them.
        for behind in [0, 99] {
            let missing = covered(BarInterval::Hour, 3, behind).missing(NOW);
            let end = datetime!(2026-12-21 12:00 UTC) - Duration::hours(1) * behind;
            assert_eq!(missing.older[0], page(BarInterval::Hour, end, 1_000));
            let first = missing.older[missing.older.len() - 1].start();
            assert_eq!(first, datetime!(2024-12-21 15:00 UTC));
        }
    }

    #[test]
    fn no_minute_is_asked_for_before_the_1000th_however_few_are_stored() {
        // Ten bars over a month, with holes between them.
        let newest = BarInterval::Minute.newest_start(NOW);
        let coverage = BarCoverage {
            interval: BarInterval::Minute,
            stored: Some(StoredBars {
                oldest: newest - Duration::days(29),
                newest,
            }),
        };
        assert_eq!(coverage.missing(NOW), MissingPages::default());
    }

    #[test]
    fn the_steps_to_an_earlier_start_are_none() {
        assert_eq!(steps(TODAY, NOW, Duration::HOUR), 10);
        assert_eq!(steps(NOW, TODAY, Duration::HOUR), 0);
    }
}
