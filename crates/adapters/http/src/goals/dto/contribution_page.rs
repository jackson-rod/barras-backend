//! `ContributionPage`: the query of `GET /api/v1/goals/{id}/contributions`.

use barras_goals::application::ListContributionsInput;
use barras_goals::domain::contribution::ContributionKey;
use barras_goals::domain::goal::GoalId;
use barras_kernel::{PageLimit, UserId};
use garde::Validate;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Which page of a goal's contributions to read. The handler documents the parameter.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ContributionPage {
    #[garde(skip)]
    cursor: Option<String>,
}

impl ContributionPage {
    pub(crate) fn into_input(
        self,
        user: UserId,
        goal: GoalId,
    ) -> Result<ListContributionsInput, ApiError> {
        let mut refusals = Refusals::default();
        let after = refusals.optional(self.cursor, |refusals, cursor| {
            refusals.read("cursor", ContributionKey::decode(cursor), IS_NOT_VALID)
        });
        let input = after.map(|after| ListContributionsInput {
            user,
            goal,
            limit: PageLimit::LARGEST,
            after,
        });
        refusals.finish(input)
    }
}
