//! `Observations`: a page of an official figure's months (BAR-32 spec §3.13).

use barras_indicators::application::ListObservationsOutput;
use barras_indicators::domain::series::Series;
use barras_kernel::fixed_code::FixedCode as _;
use serde::Serialize;
use utoipa::ToSchema;

use super::attribution::{IndicatorsAttribution, credited};
use super::figures::MonthlyValue;

/// A page of the months of an official figure, the newest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Observations {
    /// The figure asked for.
    #[schema(example = "inflation")]
    series: &'static str,
    /// What its values count: `percent`.
    #[schema(example = "percent")]
    unit: &'static str,
    #[schema(max_items = 50)]
    items: Vec<MonthlyValue>,
    /// What `cursor` takes to read the next page; `null` on the last, and always without the
    /// feature `FULL_HISTORY`.
    #[schema(example = "2022-10")]
    next_cursor: Option<String>,
    /// Whether older months exist, whether or not the person's plan lets them be read.
    more: bool,
    /// Whom the months are owed to, which the screen that shows them must say; empty when there
    /// are none.
    sources: Vec<IndicatorsAttribution>,
}

impl Observations {
    pub(crate) fn of(series: Series, output: ListObservationsOutput) -> Self {
        Self {
            series: series.code(),
            unit: series.unit(),
            items: output.items.into_iter().map(Into::into).collect(),
            next_cursor: output.next.map(|period| period.to_string()),
            more: output.more,
            sources: credited(output.sources),
        }
    }
}
