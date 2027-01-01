//! `BarStore`: where the bars are kept (BAR-34 plan R6, S1, S3).

use std::ops::Range;

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use time::{Date, OffsetDateTime};

use crate::domain::bar::{BarSeries, InstrumentBar, InstrumentClose};
use crate::domain::bar_coverage::StoredBars;
use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;

/// What is stored of an instrument's bars of an interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredCoverage {
    pub instrument: InstrumentId,
    pub interval: BarInterval,
    pub stored: StoredBars,
}

/// The bars, each keyed by its instrument, its interval and its start. Every failure is
/// `Unavailable`.
#[async_trait]
pub trait BarStore: Send + Sync {
    /// Keeps each bar, in place of the one of its key when there is one. All in one step, or none.
    /// No two are of one key.
    async fn save(&self, bars: &[InstrumentBar]) -> Result<(), MarketsError>;

    /// What is stored of each instrument and interval; one with no bar is left out. A hole is
    /// recent when the bar that ends it starts within the interval's `mended_for` before `now`.
    async fn coverage(
        &self,
        instruments: &[InstrumentId],
        now: OffsetDateTime,
    ) -> Result<Vec<StoredCoverage>, MarketsError>;

    /// The instrument's bars of the interval that start within the span, the oldest first, with its
    /// currency; none when no instrument, listed or delisted, has the id.
    async fn series(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        starts: Range<OffsetDateTime>,
    ) -> Result<Option<BarSeries>, MarketsError>;

    /// Every day of the instrument, the oldest first, as `series` gives them, when the oldest starts
    /// at `daily_from` or later. Otherwise its weeks of Bogotá, each from its Monday and made of the
    /// days it has: the open of the first, the close of the last, the highest, the lowest and the
    /// sum of the volumes. In one read.
    async fn whole_series(
        &self,
        instrument: InstrumentId,
        daily_from: OffsetDateTime,
    ) -> Result<Option<BarSeries>, MarketsError>;

    /// The close of each instrument's last bar of the interval in the 7 days that end with the day of
    /// Bogotá (`closing_span_of`), a delisted one's too. An instrument with no such bar is left out, and none is given twice.
    async fn closes(
        &self,
        interval: BarInterval,
        day: Date,
    ) -> Result<Vec<InstrumentClose>, MarketsError>;

    /// The instruments that have a bar, delisted ones included, whose bars grow old too.
    async fn instruments(&self) -> Result<Vec<InstrumentId>, MarketsError>;

    /// Deletes the instrument's bars of the interval that start before the time, and answers how
    /// many they were.
    async fn prune(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        before: OffsetDateTime,
    ) -> Result<u64, MarketsError>;
}
