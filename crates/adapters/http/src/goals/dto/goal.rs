//! `Goal`: a goal with its progress and where its money is, as every route that touches one answers
//! it.

use barras_goals::domain::measured::{HeldIn, MeasuredGoal};
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use time::Duration;
use utoipa::ToSchema;

use super::place::GoalPlace;
use crate::timestamp::Timestamp;

/// Something the person saves for.
// No `Debug`: it holds what a person saves and what for.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Goal {
    #[schema(format = "uuid")]
    id: String,
    name: String,
    /// How much to save, in `currency`.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    target: String,
    /// The currency of every amount of the goal but those said to be in a place's. It never changes.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// The day the person wants to have it by, if any.
    #[schema(format = Date)]
    due_on: Option<String>,
    /// `active`, `achieved` or `closed`.
    state: String,
    /// What is set aside for it. It may pass the target.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    saved: String,
    /// `saved` over the target, times 100, whole and rounded down: from `100.00` on, the target is
    /// reached. It may pass it.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    percent: String,
    /// What is left to save; `0.00` once the target is reached.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    remaining: String,
    /// What to set aside each month, the current one and that of `dueOn` included, to have it all by
    /// then: arithmetic on the person's own figures, never advice. `null` without a date, once it has
    /// gone by, with nothing left to save, and when the goal is not active.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    monthly: Option<String>,
    /// Where its money is, the largest amount first; empty when nothing is set aside.
    held_in: Vec<GoalHolding>,
    /// When it was achieved, by the server's clock; `null` until then. A closed goal keeps it.
    /// RFC 3339, UTC.
    #[schema(value_type = Option<String>, format = DateTime)]
    achieved_at: Option<Timestamp>,
    /// Whether the person said it was achieved, rather than what they set aside; `false` until it
    /// is.
    achieved_by_hand: bool,
    /// The whole days from its creation to `achievedAt`, and `null` with it.
    took_days: Option<i64>,
    /// When the person closed it, for good; `null` until then. RFC 3339, UTC.
    #[schema(value_type = Option<String>, format = DateTime)]
    closed_at: Option<Timestamp>,
    /// RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    created_at: Timestamp,
}

/// A goal's money in one place.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoalHolding {
    place: GoalPlace,
    /// In the goal's currency.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: String,
    /// The same money in the place's currency: `amount` itself when that is the goal's.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    place_amount: String,
    #[schema(pattern = "^[A-Z]{3}$")]
    place_currency: String,
    /// Whether the place holds at least all that the person's active and achieved goals have in it,
    /// an investment at what `GET /api/v1/investments` says it is worth. An archived one covers
    /// nothing.
    is_covered: bool,
}

impl From<MeasuredGoal> for Goal {
    fn from(measured: MeasuredGoal) -> Self {
        let state = measured.goal.state();
        let took = measured.goal.took();
        let MeasuredGoal {
            goal,
            progress,
            held_in,
        } = measured;
        Self {
            id: goal.id.to_string(),
            name: goal.name.as_str().to_owned(),
            target: goal.target.amount().to_string(),
            currency: goal.currency.as_str().to_owned(),
            due_on: goal.due_on.map(|date| date.to_string()),
            state: state.code().to_owned(),
            saved: progress.saved.amount().to_string(),
            percent: progress.percent.amount().to_string(),
            remaining: progress.remaining.amount().to_string(),
            monthly: progress.monthly.map(|monthly| monthly.amount().to_string()),
            held_in: held_in.into_iter().map(Into::into).collect(),
            achieved_at: goal.achieved.map(|achieved| achieved.at.into()),
            achieved_by_hand: goal.achieved.is_some_and(|achieved| achieved.by_hand),
            took_days: took.map(Duration::whole_days),
            closed_at: goal.closed_at.map(Into::into),
            created_at: goal.created_at.into(),
        }
    }
}

impl From<HeldIn> for GoalHolding {
    fn from(held_in: HeldIn) -> Self {
        let HeldIn {
            held,
            currency,
            is_covered,
        } = held_in;
        Self {
            place: held.place.into(),
            amount: held.amount.amount().to_string(),
            place_amount: held.in_place.amount().to_string(),
            place_currency: currency.as_str().to_owned(),
            is_covered,
        }
    }
}
