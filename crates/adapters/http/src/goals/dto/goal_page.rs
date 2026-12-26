//! `GoalPage`: the query of `GET /api/v1/goals`.

use barras_goals::application::ListGoalsInput;
use barras_goals::domain::goal::{GoalKey, GoalState};
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Which of the person's goals to read, and which page. The handler documents each parameter.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GoalPage {
    // Judged together, not by garde rules, which would answer before the other.
    #[garde(skip)]
    state: Option<String>,
    #[garde(skip)]
    cursor: Option<String>,
}

impl GoalPage {
    pub(crate) fn into_input(self, user: UserId) -> Result<ListGoalsInput, ApiError> {
        let mut refusals = Refusals::default();
        let state = refusals.optional(self.state, |refusals, code| refusals.code("state", code));
        let after = refusals.optional(self.cursor, |refusals, cursor| {
            refusals.read("cursor", GoalKey::decode(cursor), IS_NOT_VALID)
        });
        let input = state.zip(after).map(|(state, after)| ListGoalsInput {
            user,
            state: state.unwrap_or(GoalState::Active),
            after,
        });
        refusals.finish(input)
    }
}
