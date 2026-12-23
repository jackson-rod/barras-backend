//! `ObservationStore`: where the months of the official figures live (BAR-32 spec §3.13).

use async_trait::async_trait;
use time::OffsetDateTime;

use crate::domain::errors::IndicatorsError;
use crate::domain::observation::{LatestFigures, Observation};
use crate::domain::period::Period;
use crate::domain::series::Series;

/// The months of each series, one value a month. Every failure is `Unavailable`.
#[async_trait]
pub trait ObservationStore: Send + Sync {
    /// Whether any month of the series is kept.
    async fn holds(&self, series: Series) -> Result<bool, IndicatorsError>;

    /// Writes the months of the series in one step, each given once: one kept already takes the new
    /// value and `fetched_at`, since DANE revises.
    async fn upsert(
        &self,
        series: Series,
        observations: &[Observation],
        fetched_at: OffsetDateTime,
    ) -> Result<(), IndicatorsError>;

    /// The newest month of each series that has one, with the calendar month before it, every
    /// series at once, in no order.
    async fn latest(&self) -> Result<Vec<LatestFigures>, IndicatorsError>;

    /// The months of the series, the newest first: at most `limit`, those before `before` when it is
    /// given, whether or not that month is kept.
    async fn newest(
        &self,
        series: Series,
        before: Option<Period>,
        limit: u32,
    ) -> Result<Vec<Observation>, IndicatorsError>;
}
