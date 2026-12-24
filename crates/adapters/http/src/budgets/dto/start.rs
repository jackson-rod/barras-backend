//! `BudgetStart`: where the form of a first budget starts (BAR-43 spec §3.7).

use barras_budgets::domain::budget;
use barras_budgets::domain::start;
use serde::Serialize;
use utoipa::ToSchema;

use super::category::BudgetCategory;

/// What the signed-in person already said at the onboarding that a first budget may start from. The
/// app fills the form with it, and the person saves what they want.
// No `Debug`: it holds a part of what a person earns.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BudgetStart {
    /// For all expenses of a month: the net income times the part of it their plan spends. `null`
    /// when they left out either, and when it comes to nothing.
    monthly_limit: Option<MonthlyLimit>,
    /// The categories of the fixed expenses they marked, without an amount, since they gave the
    /// total alone; `null` when they left them out.
    categories: Option<Vec<BudgetCategory>>,
}

/// A limit with its currency, as `NewBudget` takes them.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MonthlyLimit {
    /// As a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    limit: String,
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
}

impl From<start::BudgetStart> for BudgetStart {
    fn from(start: start::BudgetStart) -> Self {
        let categories = start.categories.map(|categories| {
            let categories = categories.into_iter().map(budget::BudgetCategory::Default);
            categories.map(Into::into).collect()
        });
        Self {
            monthly_limit: start.monthly_limit.map(|monthly| MonthlyLimit {
                limit: monthly.limit.amount().to_string(),
                currency: monthly.currency.as_str().to_owned(),
            }),
            categories,
        }
    }
}
