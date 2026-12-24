//! `MonthSummary`: what a person earned and spent in a month, as its route answers it (BAR-43 spec
//! §3.5).

use barras_capital::domain::cash_flow;
use barras_kernel::Month;
use serde::Serialize;
use utoipa::ToSchema;

use super::attribution::CapitalAttribution;
use super::transaction_details::TransactionCategory;

/// What the signed-in person earned and spent in a month, in every currency at once: the app shows
/// the figures of the display currency, or those of COP when that one has none, and does no
/// arithmetic with money.
// No `Debug`: it holds what a person earned and spent.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MonthSummary {
    /// The month asked for, one of the person's time zone.
    #[schema(pattern = "^[0-9]{4}-(0[1-9]|1[0-2])$")]
    month: String,
    /// One per offered currency that has a rate today and had one on the day of every transaction
    /// it counts, COP always first among them. Each amount is converted at the rate of its day.
    figures: Vec<MonthFigures>,
    /// What came in and went out in a currency that had no rate on its day, which `figures` does
    /// not count: one per currency, in that currency.
    unconverted: Vec<MonthFigures>,
    /// Whom the rates of the figures are owed to, each once: the screen that shows the figures must
    /// say it.
    sources: Vec<CapitalAttribution>,
}

/// The figures of a month in one currency, which add up to the cent.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MonthFigures {
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// What came in, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    income: String,
    /// What went out: the sum of `byCategory`.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    expenses: String,
    /// The income less the expenses; below zero when more went out than came in.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    left: String,
    /// The expenses of each category that has any, the largest first.
    by_category: Vec<CategoryExpense>,
}

/// What was spent on one category.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CategoryExpense {
    /// One the person made is named by its `id`: `GET /api/v1/categories` holds its name, archived
    /// since or not.
    category: TransactionCategory,
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    amount: String,
}

impl MonthSummary {
    pub(crate) fn of(month: Month, flows: cash_flow::CashFlows) -> Self {
        Self {
            month: month.to_string(),
            figures: flows.converted.into_iter().map(Into::into).collect(),
            unconverted: flows.unconverted.into_iter().map(Into::into).collect(),
            sources: flows.sources.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<cash_flow::CashFlow> for MonthFigures {
    fn from(flow: cash_flow::CashFlow) -> Self {
        Self {
            currency: flow.currency.as_str().to_owned(),
            income: flow.income.amount().to_string(),
            expenses: flow.expenses.amount().to_string(),
            left: flow.left.amount().to_string(),
            by_category: flow.by_category.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<cash_flow::CategoryExpense> for CategoryExpense {
    fn from(expense: cash_flow::CategoryExpense) -> Self {
        Self {
            category: TransactionCategory::of(expense.category),
            amount: expense.amount.amount().to_string(),
        }
    }
}
