//! `NewMove`: the body of `POST /api/v1/goals/{id}/moves`.

use barras_goals::application::MoveMoneyInput;
use barras_goals::domain::contribution::{ContributionId, MoveDetails, MoveIds, MovePlaces};
use barras_goals::domain::goal::GoalId;
use barras_kernel::UserId;
use barras_kernel::claim::ClaimId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::amount;
use super::place::GoalPlace;
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::{Refusals, instant, record_id, required};

/// A goal's money to move from one place to another: a `take_back` and an `add` of the same amount.
// No `Debug`: it holds what a person saves. Each required field is read as an `Option`, for the
// reason `NewGoal` gives.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewMove {
    /// The id of the `take_back` it makes, a UUID version 7 the app makes once and sends on every
    /// try.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    take_back_id: Option<String>,
    /// The id of the `add` it makes, made and sent as the first, and another.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    add_id: Option<String>,
    /// The place the money leaves.
    #[garde(skip)]
    #[schema(value_type = GoalPlace, required = true, nullable = false)]
    from: Option<GoalPlace>,
    /// The place it reaches, another than the first. A credit card holds none.
    #[garde(skip)]
    #[schema(value_type = GoalPlace, required = true, nullable = false)]
    to: Option<GoalPlace>,
    /// How much, in the goal's currency: above zero, as a decimal string with at most two places.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$"
    )]
    amount: Option<String>,
    /// The same money in the currency of `from`, written as `amount` is: when that is not the
    /// goal's, and only then.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$")]
    from_amount: Option<String>,
    /// The same money in the currency of `to`, written as `amount` is: when that is not the goal's,
    /// and only then.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$")]
    to_amount: Option<String>,
    /// When it happened, in RFC 3339 with its offset, from 1900 to now.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = DateTime)]
    occurred_at: Option<String>,
}

impl NewMove {
    /// The field that holds the id of the `take_back`, and that of the `add`.
    pub(crate) const TAKE_BACK_ID: &'static str = "takeBackId";
    pub(crate) const ADD_ID: &'static str = "addId";

    pub(crate) fn into_input(self, user: UserId, goal: GoalId) -> Result<MoveMoneyInput, ApiError> {
        let mut refusals = Refusals::default();
        let ids = self.ids(&mut refusals);
        let places = self.places(&mut refusals);
        let money = required(&mut refusals, "amount", self.amount.as_deref(), amount);
        let from_amount = refusals.optional(self.from_amount, |refusals, text| {
            amount(refusals, "fromAmount", text)
        });
        let to_amount = refusals.optional(self.to_amount, |refusals, text| {
            amount(refusals, "toAmount", text)
        });
        let occurred_at = self.occurred_at.as_deref();
        let occurred_at = required(&mut refusals, "occurredAt", occurred_at, instant);
        let read = ids
            .zip(places)
            .zip(money)
            .zip(from_amount)
            .zip(to_amount)
            .zip(occurred_at);
        let (((((ids, places), amount), from_amount), to_amount), occurred_at) =
            refusals.finish(read)?;
        Ok(MoveMoneyInput {
            user,
            goal,
            ids,
            details: MoveDetails {
                places,
                amount,
                from_amount,
                to_amount,
                occurred_at,
            },
        })
    }

    fn ids(&self, refusals: &mut Refusals) -> Option<MoveIds> {
        let take_back = self.take_back_id.as_deref();
        let take_back = required(refusals, Self::TAKE_BACK_ID, take_back, record_id);
        let add = required(refusals, Self::ADD_ID, self.add_id.as_deref(), record_id);
        let id = |claim: ClaimId| ContributionId::from_uuid(claim.as_uuid());
        let (take_back, add) = take_back.zip(add)?;
        let ids = MoveIds::new(id(take_back), id(add));
        refusals.read(Self::ADD_ID, ids, IS_NOT_VALID)
    }

    fn places(&self, refusals: &mut Refusals) -> Option<MovePlaces> {
        let from = refusals.require("from", self.from.as_ref());
        let from = from.and_then(|place| place.read(refusals, "from"));
        let to = refusals.require("to", self.to.as_ref());
        let to = to.and_then(|place| place.read(refusals, "to"));
        let (from, to) = from.zip(to)?;
        refusals.read("to", MovePlaces::new(from, to), IS_NOT_VALID)
    }
}
