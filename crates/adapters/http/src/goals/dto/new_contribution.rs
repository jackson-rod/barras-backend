//! `NewContribution`: the body of `POST /api/v1/goals/{id}/contributions`.

use barras_goals::application::RecordContributionInput;
use barras_goals::domain::contribution::{ContributionDetails, ContributionId};
use barras_goals::domain::goal::GoalId;
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::amount;
use super::place::GoalPlace;
use crate::error::ApiError;
use crate::refusals::{Refusals, instant, record_id, required};

/// Money to set aside for a goal, or to take back from it.
// No `Debug`: it holds what a person saves. Each required field is read as an `Option`, for the
// reason `NewGoal` gives.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewContribution {
    /// The contribution's id, a UUID version 7 the app makes once and sends on every try.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    id: Option<String>,
    /// `add` or `take_back`.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    kind: Option<String>,
    /// How much, in the goal's currency: above zero, as a decimal string with at most two places.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$"
    )]
    amount: Option<String>,
    /// The account or the investment the money is in. A credit card holds none.
    #[garde(skip)]
    #[schema(value_type = GoalPlace, required = true, nullable = false)]
    place: Option<GoalPlace>,
    /// The same money in the place's currency, written as `amount` is: when that is not the goal's,
    /// and only then. `null` or left out within one.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$")]
    place_amount: Option<String>,
    /// When it happened, in RFC 3339 with its offset, from 1900 to now.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = DateTime)]
    occurred_at: Option<String>,
}

impl NewContribution {
    pub(crate) fn into_input(
        self,
        user: UserId,
        goal: GoalId,
    ) -> Result<RecordContributionInput, ApiError> {
        let mut refusals = Refusals::default();
        let id = required(&mut refusals, "id", self.id.as_deref(), record_id);
        let kind = refusals.require("kind", self.kind.as_deref());
        let kind = kind.and_then(|code| refusals.code("kind", code));
        let money = required(&mut refusals, "amount", self.amount.as_deref(), amount);
        let place = refusals.require("place", self.place.as_ref());
        let place = place.and_then(|place| place.read(&mut refusals, "place"));
        let place_amount = refusals.optional(self.place_amount, |refusals, text| {
            amount(refusals, "placeAmount", text)
        });
        let occurred_at = self.occurred_at.as_deref();
        let occurred_at = required(&mut refusals, "occurredAt", occurred_at, instant);
        let read = id
            .zip(kind)
            .zip(money)
            .zip(place)
            .zip(place_amount)
            .zip(occurred_at);
        let (((((id, kind), amount), place), place_amount), occurred_at) = refusals.finish(read)?;
        Ok(RecordContributionInput {
            user,
            goal,
            id: ContributionId::from_uuid(id.as_uuid()),
            contribution: ContributionDetails {
                kind,
                amount,
                place,
                place_amount,
                occurred_at,
            },
        })
    }
}
