//! `SeriesSource`: where the official figures come from (BAR-32 spec §3.13).

use async_trait::async_trait;

use crate::domain::errors::IndicatorsError;
use crate::domain::observation::PublishedMonth;
use crate::domain::period::Period;
use crate::domain::series::Series;

/// DANE's figures, as the OECD republishes them. Every failure is `SeriesFailed`.
#[async_trait]
pub trait SeriesSource: Send + Sync {
    /// The months of the series from `from` on, as published, each once, in no order:
    /// `Observation::read` judges each.
    async fn months(
        &self,
        series: Series,
        from: Period,
    ) -> Result<Vec<PublishedMonth>, IndicatorsError>;
}
