//! The bodies and the queries of the routes of goals, and their answers. A body reads each field as
//! it travels and checks it by hand through `Refusals`, as those of capital do, so that one
//! `VALIDATION_FAILED` names every field at once.

mod attribution;
mod contribution;
mod contribution_page;
mod goal;
mod goal_page;
mod goal_update;
mod goals;
mod new_contribution;
mod new_goal;
mod new_move;
mod place;

use barras_goals::domain::amount::Amount;
use barras_goals::domain::name::GoalName;

pub(super) use contribution::Contributions;
pub(super) use contribution_page::ContributionPage;
pub(super) use goal::Goal;
pub(super) use goal_page::GoalPage;
pub(super) use goal_update::GoalUpdate;
pub(super) use goals::Goals;
pub(super) use new_contribution::NewContribution;
pub(super) use new_goal::NewGoal;
pub(super) use new_move::NewMove;

use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Money above zero, by the rule of `Amount`.
fn amount(refusals: &mut Refusals, key: &str, text: &str) -> Option<Amount> {
    let amount = refusals.amount(key, text)?;
    refusals.read(key, Amount::new(amount), IS_NOT_VALID)
}

/// The name a person gives a goal, by its rule.
fn name(refusals: &mut Refusals, key: &str, text: &str) -> Option<GoalName> {
    refusals.read(key, GoalName::parse(text), IS_NOT_VALID)
}
