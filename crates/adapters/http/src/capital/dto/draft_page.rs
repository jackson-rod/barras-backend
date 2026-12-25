//! `DraftPage`: the query of `GET /api/v1/drafts`.

use barras_capital::application::ListDraftsInput;
use barras_capital::domain::draft::DraftKey;
use barras_kernel::{PageLimit, UserId};
use garde::Validate;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Which page of the person's drafts to read. The handler documents each parameter.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DraftPage {
    // Judged together, not by garde rules, which would answer before the other.
    #[garde(skip)]
    limit: Option<u32>,
    #[garde(skip)]
    after: Option<String>,
}

impl DraftPage {
    pub(crate) fn into_input(self, user: UserId) -> Result<ListDraftsInput, ApiError> {
        let mut refusals = Refusals::default();
        let limit = refusals.optional(self.limit, |refusals, limit| {
            refusals.read("limit", PageLimit::new(*limit), IS_NOT_VALID)
        });
        let after = refusals.optional(self.after, |refusals, after| {
            refusals.read("after", DraftKey::decode(after), IS_NOT_VALID)
        });
        let input = limit.zip(after).map(|(limit, after)| ListDraftsInput {
            user,
            limit: limit.unwrap_or(PageLimit::DEFAULT),
            after,
        });
        refusals.finish(input)
    }
}
