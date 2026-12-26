//! `GoalUpdate`: the body of `PUT /api/v1/goals/{id}`.

use barras_goals::application::EditGoalInput;
use barras_goals::domain::goal::{GoalChange, GoalId};
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{amount, name};
use crate::error::ApiError;
use crate::refusals::{Refusals, date, required};

/// What a goal becomes. The currency never changes: a goal in another one is another goal.
// No `Debug`: it holds what a person saves for. Each required field is read as an `Option`, for the
// reason `NewGoal` gives.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GoalUpdate {
    /// 1 to 60 characters once trimmed, on one line.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    name: Option<String>,
    /// How much to save: above zero, as a decimal string with at most two places.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$"
    )]
    target: Option<String>,
    /// The day to have it by: the one it has, or one after today in the person's time zone; `null`
    /// or left out for none.
    #[garde(skip)]
    #[schema(format = Date)]
    due_on: Option<String>,
}

impl GoalUpdate {
    pub(crate) fn into_input(self, user: UserId, id: GoalId) -> Result<EditGoalInput, ApiError> {
        let mut refusals = Refusals::default();
        let name = required(&mut refusals, "name", self.name.as_deref(), name);
        let target = required(&mut refusals, "target", self.target.as_deref(), amount);
        let due_on = refusals.optional(self.due_on, |refusals, day| date(refusals, "dueOn", day));
        let ((name, target), due_on) = refusals.finish(name.zip(target).zip(due_on))?;
        let change = GoalChange {
            name,
            target,
            due_on,
        };
        Ok(EditGoalInput { user, id, change })
    }
}
