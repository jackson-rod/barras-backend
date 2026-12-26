//! `Goals`: the summary of a person's active goals, and a page of their goals of one state.

use barras_goals::application::ListGoalsOutput;
use barras_goals::domain::summary::{Summary, Sums, Unconverted};
use serde::Serialize;
use utoipa::ToSchema;

use super::attribution::GoalsAttribution;
use super::goal::Goal;

/// The signed-in person's goals.
// No `Debug`: it holds what a person saves and what for.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Goals {
    summary: GoalsSummary,
    /// The goals of the state asked for.
    #[schema(max_items = 50)]
    items: Vec<Goal>,
    /// What `cursor` takes to read the next page; `null` on the last.
    next_cursor: Option<String>,
    /// Whom the rates of `summary` are owed to, each once: the screen that shows it must say it.
    /// Empty when no rate was used.
    sources: Vec<GoalsAttribution>,
}

/// The person's active goals together, whatever state was asked for.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoalsSummary {
    /// How many are active.
    count: usize,
    /// The person's display currency.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// `null` when `currency` has no rate today: every goal is then in `unconverted`.
    sums: Option<GoalsSums>,
    /// What `sums` leaves out, since its currency has no rate today: one per currency, in that
    /// currency.
    unconverted: Vec<UnconvertedGoals>,
}

/// What the active goals add up to, in the summary's currency, at the rates of today.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoalsSums {
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    saved: String,
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    targets: String,
    /// `saved` over `targets`, times 100, whole and rounded down; `null` when `targets` is `0.00`.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    percent: Option<String>,
}

/// The active goals in a currency without a rate.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnconvertedGoals {
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    saved: String,
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    targets: String,
}

impl From<ListGoalsOutput> for Goals {
    fn from(output: ListGoalsOutput) -> Self {
        Self {
            summary: output.summary.into(),
            items: output.goals.items.into_iter().map(Into::into).collect(),
            next_cursor: output.goals.next.map(|next| next.as_str().to_owned()),
            sources: output.sources.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<Summary> for GoalsSummary {
    fn from(summary: Summary) -> Self {
        Self {
            count: summary.count,
            currency: summary.currency.as_str().to_owned(),
            sums: summary.sums.map(Into::into),
            unconverted: summary.unconverted.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<Sums> for GoalsSums {
    fn from(sums: Sums) -> Self {
        Self {
            saved: sums.saved.amount().to_string(),
            targets: sums.targets.amount().to_string(),
            percent: sums.percent.map(|percent| percent.amount().to_string()),
        }
    }
}

impl From<Unconverted> for UnconvertedGoals {
    fn from(left_out: Unconverted) -> Self {
        Self {
            currency: left_out.currency.as_str().to_owned(),
            saved: left_out.saved.amount().to_string(),
            targets: left_out.targets.amount().to_string(),
        }
    }
}
