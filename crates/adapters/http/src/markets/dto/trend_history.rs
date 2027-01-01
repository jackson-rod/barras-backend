//! `TrendHistoryQuery` and `TrendHistory`: how far back an instrument's history of the trends goes,
//! and its points (BAR-56 plan R7).

use barras_markets::domain::trend_history::{self, TrendRange};
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::trend::INFORMATIONAL_ONLY;
use crate::error::ApiError;
use crate::refusals::Refusals;
use crate::timestamp::Timestamp;

/// How far back the history goes.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TrendHistoryQuery {
    #[garde(skip)]
    range: Option<String>,
}

impl TrendHistoryQuery {
    pub(crate) fn into_range(self) -> Result<TrendRange, ApiError> {
        let mut refusals = Refusals::default();
        let range = refusals
            .require("range", self.range)
            .and_then(|range| refusals.code::<TrendRange>("range", &range));
        refusals.finish(range)
    }
}

/// Where an instrument was in the trends, every point of its range at once.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrendHistory {
    /// What each point stands for: `1h`, or `1d`, a day of Bogotá.
    #[schema(pattern = "^1[hd]$")]
    interval: String,
    /// The points, the oldest first. An hour or a day in which the instrument was not ranked has
    /// none.
    #[schema(max_items = 744)]
    points: Vec<TrendHistoryPoint>,
    /// Always `INFORMATIONAL_ONLY`: the screen that shows the history must say that it is
    /// informative and no advice.
    #[schema(example = "INFORMATIONAL_ONLY")]
    disclaimer: String,
}

/// An instrument's place in the trends over an hour or a day.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrendHistoryPoint {
    /// When the hour or the day starts. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    starts_at: Timestamp,
    /// Its place, from 1: the best of a day's hours.
    #[schema(minimum = 1)]
    rank: u32,
    /// Its score in that place, from 0 to 100: the highest, when it held it more than once.
    #[schema(maximum = 100)]
    score: u8,
}

impl From<trend_history::TrendHistory> for TrendHistory {
    fn from(history: trend_history::TrendHistory) -> Self {
        let points = history.points.into_iter();
        Self {
            interval: history.interval.code().to_owned(),
            points: points
                .map(|point| TrendHistoryPoint {
                    starts_at: point.starts_at.into(),
                    rank: point.rank,
                    score: point.score,
                })
                .collect(),
            disclaimer: INFORMATIONAL_ONLY.to_owned(),
        }
    }
}
