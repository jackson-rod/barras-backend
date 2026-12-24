//! `ObservationPage`: the query of an official figure's months, a page of them.

use barras_indicators::application::ListObservationsInput;
use barras_indicators::domain::period::Period;
use barras_kernel::Entitlements;
use garde::Validate;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Of which figure, and before which month.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ObservationPage {
    // Both judged together, not by a garde rule, which would answer before the other.
    #[garde(skip)]
    series: Option<String>,
    #[garde(skip)]
    cursor: Option<String>,
}

impl ObservationPage {
    /// The page asked for by a person with these entitlements, or every parameter that breaks its
    /// rule.
    pub(crate) fn into_input(
        self,
        entitlements: Entitlements,
    ) -> Result<ListObservationsInput, ApiError> {
        let mut refusals = Refusals::default();
        let series = refusals
            .require("series", self.series)
            .and_then(|code| refusals.code("series", &code));
        let before = refusals.optional(self.cursor, |refusals, cursor| {
            refusals.read("cursor", Period::parse(cursor), IS_NOT_VALID)
        });
        let (series, before) = refusals.finish(series.zip(before))?;
        Ok(ListObservationsInput {
            series,
            before,
            entitlements,
        })
    }
}
