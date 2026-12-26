//! `NewGoal`: the body of `POST /api/v1/goals`.

use barras_goals::application::CreateGoalInput;
use barras_goals::domain::goal::{self, GoalId};
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{amount, name};
use crate::error::ApiError;
use crate::refusals::{Refusals, date, record_id, required};

/// Something new to save for.
// No `Debug`: it holds what a person saves for. Each required field is read as an `Option`, so that
// one missing is refused beside the others.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewGoal {
    /// The goal's id, a UUID version 7 the app makes once and sends on every try.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    id: Option<String>,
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
    /// A code of `currencies` in `GET /api/v1/options`. It never changes.
    #[garde(skip)]
    #[schema(required = true, nullable = false, pattern = "^[A-Z]{3}$")]
    currency: Option<String>,
    /// The day to have it by, after today in the person's time zone; `null` or left out for none.
    #[garde(skip)]
    #[schema(format = Date)]
    due_on: Option<String>,
}

impl NewGoal {
    pub(crate) fn into_input(self, user: UserId) -> Result<CreateGoalInput, ApiError> {
        let mut refusals = Refusals::default();
        let id = required(&mut refusals, "id", self.id.as_deref(), record_id);
        let name = required(&mut refusals, "name", self.name.as_deref(), name);
        let target = required(&mut refusals, "target", self.target.as_deref(), amount);
        let currency = refusals.require("currency", self.currency.as_deref());
        let currency = currency.and_then(|code| refusals.currency("currency", code));
        let due_on = refusals.optional(self.due_on, |refusals, day| date(refusals, "dueOn", day));
        let read = id.zip(name).zip(target).zip(currency).zip(due_on);
        let ((((id, name), target), currency), due_on) = refusals.finish(read)?;
        Ok(CreateGoalInput {
            user,
            id: GoalId::from_uuid(id.as_uuid()),
            goal: goal::NewGoal {
                name,
                target,
                currency,
                due_on,
            },
        })
    }
}
