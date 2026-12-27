//! `Trends`, `TrendingMarket` and `InstrumentTrend`: the instruments ranked by what is happening to
//! them, as their list and an instrument's page answer them (BAR-32 spec §3.11; BAR-38 plan).

use barras_markets::application::ListTrendsOutput;
use barras_markets::domain::trend::{Trend, TrendListing, TrendReason};
use serde::Serialize;
use utoipa::ToSchema;

use super::Instrument;
use super::market::{Market, MarketAttribution, MarketQuote};
use crate::timestamp::Timestamp;

/// What every answer of the trends says of itself: it informs, and advises nobody (ADR-0022).
pub(super) const INFORMATIONAL_ONLY: &str = "INFORMATIONAL_ONLY";

/// The trends: the instruments ranked by how much is happening to them, the same list for everyone.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Trends {
    /// The first of the ranking, in its order: 8 at most, or 50 for a plan with
    /// `ALL_SUGGESTIONS`.
    #[schema(max_items = 50)]
    items: Vec<TrendingMarket>,
    /// Whether others are ranked after the last one here.
    more: bool,
    /// When the ranking was made, the same for every item; `null` when nothing is ranked. RFC 3339,
    /// UTC.
    #[schema(value_type = Option<String>, format = DateTime)]
    computed_at: Option<Timestamp>,
    /// Always `INFORMATIONAL_ONLY`: the screen that shows the list must say that it is informative
    /// and no advice.
    #[schema(example = "INFORMATIONAL_ONLY")]
    disclaimer: String,
    /// Whom the prices are owed to, which the screen that shows them must say; empty when no item
    /// is priced by a source.
    sources: Vec<MarketAttribution>,
}

/// An instrument in the list of trends.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrendingMarket {
    instrument: Instrument,
    /// Its latest quote, however old: `at` says when it was given. `null` when it has none.
    quote: Option<MarketQuote>,
    /// The closes of its last 24 hourly bars, the oldest first, in the instrument's currency, each
    /// a decimal string: fewer when fewer exist, and the last of the hour under way.
    #[schema(max_items = 24)]
    sparkline: Vec<String>,
    /// Its place, from 1. A place is missing from the list when its instrument was delisted since.
    #[schema(minimum = 1)]
    rank: u32,
    /// How much is happening to it next to the others, from 0 to 100: its move, its volume and its
    /// news over 24 hours.
    #[schema(maximum = 100)]
    score: u8,
    /// What happened to it, none or more of `PRICE_UP`, `PRICE_DOWN`, `VOLUME_SURGE` and
    /// `IN_THE_NEWS`.
    #[schema(example = json!(["PRICE_UP", "VOLUME_SURGE"]))]
    reasons: Vec<String>,
}

/// An instrument's place in the trends.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstrumentTrend {
    /// Its place, from 1.
    #[schema(minimum = 1)]
    rank: u32,
    /// How much is happening to it next to the others, from 0 to 100: its move, its volume and its
    /// news over 24 hours.
    #[schema(maximum = 100)]
    score: u8,
    /// What happened to it, none or more of `PRICE_UP`, `PRICE_DOWN`, `VOLUME_SURGE` and
    /// `IN_THE_NEWS`.
    #[schema(example = json!(["PRICE_UP", "VOLUME_SURGE"]))]
    reasons: Vec<String>,
    /// When the ranking was made. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    computed_at: Timestamp,
}

impl From<ListTrendsOutput> for Trends {
    fn from(list: ListTrendsOutput) -> Self {
        Self {
            items: list.items.into_iter().map(Into::into).collect(),
            more: list.more,
            computed_at: list.computed_at.map(Timestamp::from),
            disclaimer: INFORMATIONAL_ONLY.to_owned(),
            sources: list.attributions.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<TrendListing> for TrendingMarket {
    fn from(TrendListing { listing, trend }: TrendListing) -> Self {
        let market = Market::from(listing);
        Self {
            instrument: market.instrument,
            quote: market.quote,
            sparkline: market.sparkline,
            rank: trend.rank,
            score: trend.score,
            reasons: codes(&trend.reasons),
        }
    }
}

impl From<Trend> for InstrumentTrend {
    fn from(trend: Trend) -> Self {
        Self {
            rank: trend.rank,
            score: trend.score,
            reasons: codes(&trend.reasons),
            computed_at: trend.computed_at.into(),
        }
    }
}

fn codes(reasons: &[TrendReason]) -> Vec<String> {
    reasons
        .iter()
        .map(|reason| reason.code().to_owned())
        .collect()
}
