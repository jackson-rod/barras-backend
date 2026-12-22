//! `BarsReport`: what a run of the bars could not read or write, for its caller to log (BAR-34
//! plan R6, R12, S4), and the reading of a page, which the runs share.

use std::collections::BTreeMap;

use barras_kernel::bogota_date;
use time::{Date, OffsetDateTime};

use crate::domain::bar::{Bar, InstrumentBar};
use crate::domain::bar_coverage::BarPage;
use crate::domain::bogota_days::bogota_days;
use crate::domain::errors::MarketsError;
use crate::domain::instrument::SourcedInstrument;
use crate::domain::symbol::Symbol;
use crate::ports::{MarketSource, SourceBars};

/// A pair whose bars could not be read or written.
#[derive(Debug)]
pub struct FailedPair {
    pub symbol: Symbol,
    pub error: MarketsError,
}

/// What a run left out. What it does not name was read and written.
#[derive(Debug, Default)]
pub struct BarsReport {
    /// The pairs the source no longer knows, which fail no run: `MARKET_PAIR_MISSING` in the log.
    pub missing: Vec<Symbol>,
    /// The pairs of which a bar was left out, a number of it or its start being refused, each named
    /// once: `MARKET_NUMBER_REFUSED` in the log.
    pub refused: Vec<Symbol>,
    /// One for each read or write that failed: any of them fails the run.
    pub failed: Vec<FailedPair>,
}

/// The source's answer to a page, held to it.
pub(super) struct ReadPage {
    pub bars: Vec<Bar>,
    /// Whether the source answered nothing at all: before the page's end the pair has no bar.
    pub is_empty: bool,
    refused: Vec<OffsetDateTime>,
}

impl BarsReport {
    pub(super) fn is_missing(&self, instrument: &SourcedInstrument) -> bool {
        self.missing.contains(&instrument.symbol)
    }

    /// The bars of a page, each start once and none out of the page: over a hole of the source its
    /// answer reaches further back, where a day would be built from its last hours alone. One that
    /// starts between two of the page's starts is refused. So they are never more than the page's
    /// limit. None when they could not be read, which the report then says.
    pub(super) async fn read(
        &mut self,
        source: &dyn MarketSource,
        instrument: &SourcedInstrument,
        page: BarPage,
    ) -> Option<ReadPage> {
        let (bars, mut refused) = match source.bars(&instrument.pair, page).await {
            Ok(SourceBars::Found { bars, refused }) => (bars, refused),
            Ok(SourceBars::PairUnknown) => {
                self.missing.push(instrument.symbol.clone());
                return None;
            }
            Err(error) => {
                self.fail(instrument, error);
                return None;
            }
        };
        let is_empty = bars.is_empty() && refused.is_empty();
        let mut kept = BTreeMap::new();
        let of_the_page = page.start()..=page.end;
        for bar in bars {
            let starts_at = bar.starts_at();
            if !of_the_page.contains(&starts_at) {
                continue;
            }
            if page.is_in_step(starts_at) {
                kept.insert(starts_at, bar);
            } else {
                refused.push(starts_at);
            }
        }
        if !refused.is_empty() {
            self.refuse(instrument);
        }
        Some(ReadPage {
            bars: kept.into_values().collect(),
            is_empty,
            refused,
        })
    }

    /// The Bogotá days of a page of hours. A day that misses an hour because it was refused is
    /// left out with it: it would pass for whole.
    pub(super) fn days(&mut self, instrument: &SourcedInstrument, hours: &ReadPage) -> Vec<Bar> {
        let broken: Vec<Date> = hours.refused.iter().copied().map(bogota_date).collect();
        let mut days = Vec::new();
        for day in bogota_days(&hours.bars) {
            match day {
                Ok(day) if broken.contains(&bogota_date(day.starts_at())) => {}
                Ok(day) => days.push(day),
                Err(_) => self.refuse(instrument),
            }
        }
        days
    }

    pub(super) fn fail(&mut self, instrument: &SourcedInstrument, error: MarketsError) {
        self.failed.push(FailedPair {
            symbol: instrument.symbol.clone(),
            error,
        });
    }

    fn refuse(&mut self, instrument: &SourcedInstrument) {
        if !self.refused.contains(&instrument.symbol) {
            self.refused.push(instrument.symbol.clone());
        }
    }
}

/// The bars, as the instrument's.
pub(super) fn of(instrument: &SourcedInstrument, bars: Vec<Bar>) -> Vec<InstrumentBar> {
    let instrument = instrument.id;
    bars.into_iter()
        .map(|bar| InstrumentBar { instrument, bar })
        .collect()
}

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;
    use time::Duration;
    use time::macros::datetime;

    use super::*;
    use crate::domain::bar::BarFigures;
    use crate::domain::bar_interval::BarInterval;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::domain::market_number::MarketNumber;
    use crate::testing::{FakePair, FakeSource, sample, sample_bar, sourced};

    /// The last hour of the 20th in Bogotá.
    const END: OffsetDateTime = datetime!(2026-12-21 04:00 UTC);

    fn bitcoin() -> SourcedInstrument {
        sourced(&sample("BTC-USD", "Bitcoin", Crypto))
    }

    fn hours(limit: u32) -> BarPage {
        BarPage {
            interval: BarInterval::Hour,
            end: END,
            limit,
        }
    }

    async fn read(pair: FakePair, page: BarPage) -> (BarsReport, ReadPage) {
        let mut report = BarsReport::default();
        let source = FakeSource::with([("btcusd", pair)]);
        let read = report.read(&source, &bitcoin(), page).await.unwrap();
        (report, read)
    }

    #[tokio::test]
    async fn over_a_hole_of_the_source_nothing_before_the_page_is_taken() {
        let pair = FakePair {
            lacks: vec![END, END - Duration::HOUR],
            repeats: true,
            ..FakePair::listed_at(END - Duration::days(9))
        };
        let (_, page) = read(pair.clone(), hours(4)).await;
        let starts: Vec<_> = page.bars.iter().map(Bar::starts_at).collect();
        assert_eq!(starts, [END - Duration::hours(3), END - Duration::hours(2)]);
        // A page that is all hole is not the end of the pair's bars.
        let (_, page) = read(pair, hours(2)).await;
        assert_eq!((page.bars.len(), page.is_empty), (0, false));
    }

    #[tokio::test]
    async fn a_bar_off_the_hours_is_refused_with_its_day_and_no_page_passes_its_limit() {
        let pair = FakePair {
            adds: vec![
                END - Duration::hours(30) + Duration::SECOND,
                // Out of the page, on either side.
                END + Duration::HOUR,
                END - Duration::hours(72),
            ],
            repeats: true,
            ..FakePair::listed_at(END - Duration::days(9))
        };
        let (mut report, page) = read(pair, hours(72)).await;
        let starts: Vec<_> = page.bars.iter().map(Bar::starts_at).collect();
        let whole: Vec<_> = (0..72)
            .rev()
            .map(|ago| END - Duration::hours(ago))
            .collect();
        assert_eq!(starts, whole);
        assert_eq!(report.refused, [bitcoin().symbol]);
        let days = report.days(&bitcoin(), &page);
        let days: Vec<_> = days.iter().map(Bar::starts_at).collect();
        assert_eq!(
            days,
            [
                datetime!(2026-12-18 05:00 UTC),
                datetime!(2026-12-20 05:00 UTC)
            ]
        );
    }

    #[tokio::test]
    async fn a_day_that_misses_a_refused_hour_is_left_out_and_its_pair_named_once() {
        let pair = FakePair {
            refuses: vec![END - Duration::hours(30), END - Duration::hours(31)],
            ..FakePair::listed_at(END - Duration::days(9))
        };
        let (mut report, page) = read(pair, hours(72)).await;
        let days = report.days(&bitcoin(), &page);
        let starts: Vec<_> = days.iter().map(Bar::starts_at).collect();
        assert_eq!(
            starts,
            [
                datetime!(2026-12-18 05:00 UTC),
                datetime!(2026-12-20 05:00 UTC)
            ]
        );
        assert_eq!(report.refused, [bitcoin().symbol]);
    }

    #[tokio::test]
    async fn a_day_whose_volume_no_number_holds_is_left_out_and_its_pair_named() {
        let huge = |start| {
            let volume = MarketNumber::new(Decimal::from(600_000_000_000_000_000_i64)).unwrap();
            let figures = BarFigures {
                volume,
                ..sample_bar(BarInterval::Hour, start).figures()
            };
            Bar::new(BarInterval::Hour, start, figures).unwrap()
        };
        let page = ReadPage {
            bars: vec![huge(END - Duration::HOUR), huge(END)],
            is_empty: false,
            refused: Vec::new(),
        };
        let mut report = BarsReport::default();
        assert_eq!(report.days(&bitcoin(), &page), []);
        assert_eq!(report.refused, [bitcoin().symbol]);
    }
}
