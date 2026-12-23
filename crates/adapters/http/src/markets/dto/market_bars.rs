//! `BarsQuery` and `MarketBars`: the range a chart asks for, and its bars (BAR-32 spec §3.8).

use barras_markets::domain::bar;
use barras_markets::domain::bar_range::BarRange;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::refusals::Refusals;
use crate::timestamp::Timestamp;

/// How far back a chart goes.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BarsQuery {
    #[garde(skip)]
    range: Option<String>,
}

impl BarsQuery {
    pub(crate) fn into_range(self) -> Result<BarRange, ApiError> {
        let mut refusals = Refusals::default();
        let range = refusals
            .require("range", self.range)
            .and_then(|range| refusals.code::<BarRange>("range", &range));
        refusals.finish(range)
    }
}

/// An instrument's chart: every bar of its range at once.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarketBars {
    /// The currency of the prices.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// How long each bar lasts: `1m`, `1h` or `1d`, a day of Bogotá.
    #[schema(pattern = "^1[mhd]$")]
    interval: String,
    /// The bars, the oldest first. An interval without trades may have none.
    #[schema(max_items = 1440)]
    bars: Vec<MarketBar>,
}

/// What a price did in an interval. Every number is a decimal string.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarketBar {
    /// When the interval starts. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    starts_at: Timestamp,
    #[schema(example = "88250.5")]
    open: String,
    #[schema(example = "88290")]
    high: String,
    #[schema(example = "88241.25")]
    low: String,
    #[schema(example = "88275.75")]
    close: String,
    /// What was traded, in the instrument, such as bitcoins.
    #[schema(example = "0.38729419")]
    volume: String,
}

impl From<bar::BarSeries> for MarketBars {
    fn from(series: bar::BarSeries) -> Self {
        Self {
            currency: series.currency.as_str().to_owned(),
            interval: series.interval.code().to_owned(),
            bars: series.bars.iter().map(MarketBar::from).collect(),
        }
    }
}

impl From<&bar::Bar> for MarketBar {
    fn from(bar: &bar::Bar) -> Self {
        let figures = bar.figures();
        Self {
            starts_at: bar.starts_at().into(),
            open: figures.open.decimal().to_string(),
            high: figures.high.decimal().to_string(),
            low: figures.low.decimal().to_string(),
            close: figures.close.decimal().to_string(),
            volume: figures.volume.decimal().to_string(),
        }
    }
}
