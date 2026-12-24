//! `Budget` and `Budgets`: a person's limits with how they are going, as the routes answer them.

use barras_budgets::application::{Days, ListBudgetsOutput};
use barras_budgets::domain::progress::{MeasuredBudget, Progress, Unconverted};
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::attribution::BudgetsAttribution;
use super::category::BudgetCategory;

/// The signed-in person's budgets, and the days their progress is of.
// No `Debug`: it holds what a person spends.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Budgets {
    /// The current month.
    month: BudgetDays,
    /// The current week, from Monday to Sunday.
    week: BudgetDays,
    /// The oldest first.
    budgets: Vec<Budget>,
    /// Whom the rates of the progress are owed to, each once: the screen that shows the progress
    /// must say it.
    sources: Vec<BudgetsAttribution>,
}

/// The first and the last day of a period, both included, in the person's time zone.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BudgetDays {
    #[schema(format = Date)]
    first: String,
    #[schema(format = Date)]
    last: String,
}

/// A limit on what the person spends in each month or each week.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Budget {
    #[schema(format = "uuid")]
    id: String,
    /// The category of expenses it is on, archived since or not: `GET /api/v1/categories` holds
    /// its name. `null` for all expenses together.
    category: Option<BudgetCategory>,
    /// `month` or `week`.
    period: String,
    /// The most to spend, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    limit: String,
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// How it is going in the current period; `null` when its currency lacks a rate on one of the
    /// days that count, since a part would be missing, or one of its numbers is too large to show.
    progress: Option<BudgetProgress>,
}

/// What was spent against a budget's limit in its current period, in its currency.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BudgetProgress {
    /// Each expense in another currency is converted at the rate of its day.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    spent: String,
    /// The limit less what was spent. Its sign says whether the limit is passed: below zero once it
    /// is, `0.00` when it is exactly met.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    remaining: String,
    /// What was spent over the limit, times 100, rounded: `100.00` may be just under the limit, on
    /// it or just past it, which the sign of `remaining` tells.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    percent: String,
    /// The expenses `spent` does not count, since their currency had no rate on their day: one per
    /// currency, in that currency.
    unconverted: Vec<UnconvertedExpenses>,
}

/// Some expenses in a currency without a rate.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnconvertedExpenses {
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    amount: String,
}

impl From<ListBudgetsOutput> for Budgets {
    fn from(output: ListBudgetsOutput) -> Self {
        Self {
            month: output.month.into(),
            week: output.week.into(),
            budgets: output.budgets.into_iter().map(Into::into).collect(),
            sources: output.sources.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<Days> for BudgetDays {
    fn from(days: Days) -> Self {
        Self {
            first: days.first.to_string(),
            last: days.last.to_string(),
        }
    }
}

impl From<MeasuredBudget> for Budget {
    fn from(measured: MeasuredBudget) -> Self {
        let MeasuredBudget { budget, progress } = measured;
        Self {
            id: budget.id.to_string(),
            category: budget.category.map(Into::into),
            period: budget.period.code().to_owned(),
            limit: budget.limit.amount().to_string(),
            currency: budget.currency.as_str().to_owned(),
            progress: progress.map(Into::into),
        }
    }
}

impl From<Progress> for BudgetProgress {
    fn from(progress: Progress) -> Self {
        Self {
            spent: progress.spent.amount().to_string(),
            remaining: progress.remaining.amount().to_string(),
            percent: progress.percent.amount().to_string(),
            unconverted: progress.unconverted.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<Unconverted> for UnconvertedExpenses {
    fn from(left_out: Unconverted) -> Self {
        Self {
            currency: left_out.currency.as_str().to_owned(),
            amount: left_out.amount.amount().to_string(),
        }
    }
}
