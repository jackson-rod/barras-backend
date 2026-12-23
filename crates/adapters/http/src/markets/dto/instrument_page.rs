//! `InstrumentPage`: the query of the catalog's list and of Mercados', a page of either (BAR-33
//! plan R5, R6).

use barras_kernel::{InstrumentId, PageLimit};
use barras_markets::application::ListInstrumentsInput;
use barras_markets::domain::instrument::InstrumentFilter;
use barras_markets::domain::instrument_class::InstrumentClass;
use barras_markets::domain::search_text::SearchText;
use garde::Validate;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Which page to read, and what the instruments on it must be.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InstrumentPage {
    // Each judged beside the others, not by a garde rule, which would answer before them.
    #[garde(skip)]
    limit: Option<u32>,
    #[garde(skip)]
    after: Option<String>,
    #[garde(skip)]
    class: Option<String>,
    #[garde(skip)]
    q: Option<String>,
}

impl InstrumentPage {
    /// The page asked for, of `default` instruments when it names no limit, or every parameter
    /// that breaks its rule.
    pub(crate) fn into_input(self, default: PageLimit) -> Result<ListInstrumentsInput, ApiError> {
        let mut refusals = Refusals::default();
        let limit = refusals.optional(self.limit, |refusals, limit| {
            refusals.read("limit", PageLimit::new(*limit), IS_NOT_VALID)
        });
        let after = refusals.optional(self.after, |refusals, after| {
            refusals.read("after", InstrumentId::parse(after), IS_NOT_VALID)
        });
        let class = refusals.optional(self.class, |refusals, class| {
            refusals.code::<InstrumentClass>("class", class)
        });
        let text = refusals.optional(self.q, |refusals, text| {
            refusals.read("q", SearchText::new(text), IS_NOT_VALID)
        });
        let ((limit, after), (class, text)) =
            refusals.finish(limit.zip(after).zip(class.zip(text)))?;
        Ok(ListInstrumentsInput {
            filter: InstrumentFilter { class, text },
            limit: limit.unwrap_or(default),
            after,
        })
    }
}
