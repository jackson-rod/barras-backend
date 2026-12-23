//! `Indicators`: the figures of today (BAR-32 spec §3.13; BAR-39 plan R11).

use barras_indicators::application::{GetIndicatorsOutput, SeriesFigures};
use barras_indicators::domain::in_force::RateInForce;
use barras_indicators::domain::observation::Observation;
use barras_kernel::fixed_code::FixedCode as _;
use barras_kernel::round_money;
use serde::Serialize;
use utoipa::ToSchema;

use super::attribution::{IndicatorsAttribution, credited};

/// The official figures of today. One that Barras does not have is `null`, and never hides the
/// others.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Indicators {
    /// Always `inflation` and `unemployment`, in that order.
    series: Vec<OfficialFigure>,
    /// The dollar's rate of today in Bogotá; `null` when Barras has none.
    trm: Option<Trm>,
    /// Whom the figures shown are owed to, which the screen that shows them must say; empty when
    /// there are none.
    sources: Vec<IndicatorsAttribution>,
}

/// An official figure, published once a month.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OfficialFigure {
    /// `inflation`, the yearly change of the consumer prices, or `unemployment`.
    #[schema(example = "inflation")]
    code: &'static str,
    /// What its values count: `percent`.
    #[schema(example = "percent")]
    unit: &'static str,
    /// Its newest month; `null` when Barras has none.
    latest: Option<MonthlyValue>,
    /// The calendar month before `latest`; `null` when Barras does not have that one.
    previous: Option<MonthlyValue>,
}

/// The value of an official figure in a month.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MonthlyValue {
    /// The month, `YYYY-MM`.
    #[schema(pattern = r"^\d{4}-\d{2}$", example = "2026-11")]
    period: String,
    /// In the figure's unit, with two decimals; below zero when prices fell.
    #[schema(pattern = r"^-?\d+\.\d{2}$", example = "6.62")]
    value: String,
}

/// The TRM, the dollar's official rate.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Trm {
    /// The pesos a dollar is worth, with two decimals.
    #[schema(pattern = r"^\d+\.\d{2}$", example = "4012.35")]
    value: String,
    /// Always `COP`.
    #[schema(example = "COP")]
    currency: &'static str,
    /// The day it is of: today in Bogotá, or an earlier one while today's is missing.
    #[schema(format = "date")]
    date: String,
}

impl From<GetIndicatorsOutput> for Indicators {
    fn from(output: GetIndicatorsOutput) -> Self {
        Self {
            series: output.series.into_iter().map(Into::into).collect(),
            trm: output.trm.map(Into::into),
            sources: credited(output.sources),
        }
    }
}

impl From<SeriesFigures> for OfficialFigure {
    fn from(figures: SeriesFigures) -> Self {
        Self {
            code: figures.series.code(),
            unit: figures.series.unit(),
            latest: figures.latest.map(Into::into),
            previous: figures.previous.map(Into::into),
        }
    }
}

impl From<Observation> for MonthlyValue {
    fn from(observation: Observation) -> Self {
        Self {
            period: observation.period.to_string(),
            value: observation.value.to_string(),
        }
    }
}

impl From<RateInForce> for Trm {
    fn from(rate: RateInForce) -> Self {
        Self {
            // The store keeps six decimals, and the TRM is published with two.
            value: format!("{:.2}", round_money(rate.cop_per_unit.value())),
            currency: "COP",
            date: rate.valid_on.to_string(),
        }
    }
}
