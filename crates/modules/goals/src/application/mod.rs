//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod achieve_goal;
mod close_goal;
mod create_goal;
mod delete_contribution;
mod edit_goal;
mod get_goal;
mod list_contributions;
mod list_goals;
mod move_money;
mod record_contribution;
mod services;

pub use achieve_goal::AchieveGoal;
pub use close_goal::CloseGoal;
pub use create_goal::{CreateGoal, CreateGoalInput};
pub use delete_contribution::{DeleteContribution, DeleteContributionInput};
pub use edit_goal::{EditGoal, EditGoalInput};
pub use get_goal::GetGoal;
pub use list_contributions::{ListContributions, ListContributionsInput, ListedContribution};
pub use list_goals::{ListGoals, ListGoalsInput, ListGoalsOutput};
pub use move_money::{MoveMoney, MoveMoneyInput};
pub use record_contribution::{RecordContribution, RecordContributionInput};

#[cfg(test)]
pub(crate) mod tests;
