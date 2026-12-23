//! `HeadlinePage`: the query of the headlines, a page of them.

use barras_kernel::{Entitlements, InstrumentId};
use barras_news::application::ListHeadlinesInput;
use barras_news::domain::headline::HeadlineId;
use garde::Validate;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Of which instrument, and after which headline.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HeadlinePage {
    // Both judged together, not by a garde rule, which would answer before the other.
    #[garde(skip)]
    instrument_id: Option<String>,
    #[garde(skip)]
    cursor: Option<String>,
}

impl HeadlinePage {
    /// The page asked for by a person with these entitlements, or every parameter that breaks its
    /// rule.
    pub(crate) fn into_input(
        self,
        entitlements: Entitlements,
    ) -> Result<ListHeadlinesInput, ApiError> {
        let mut refusals = Refusals::default();
        let instrument = refusals.optional(self.instrument_id, |refusals, id| {
            refusals.read("instrumentId", InstrumentId::parse(id), IS_NOT_VALID)
        });
        let after = refusals.optional(self.cursor, |refusals, cursor| {
            refusals.read("cursor", HeadlineId::parse(cursor), IS_NOT_VALID)
        });
        let (instrument, after) = refusals.finish(instrument.zip(after))?;
        Ok(ListHeadlinesInput {
            instrument,
            after,
            entitlements,
        })
    }
}
