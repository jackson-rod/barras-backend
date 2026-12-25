//! `BudgetCategory`: the category of expenses a budget is on, as it travels (BAR-43 spec §3.4).

use barras_budgets::domain::budget::{self, CategoryId};
use barras_kernel::fixed_code::FixedCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// A category of expenses, by its `code` or by its `id`: one of the two, and the other `null` or
/// left out.
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BudgetCategory {
    /// A category everyone has: a code of `defaults` in `GET /api/v1/categories`, of kind
    /// `expense`.
    code: Option<String>,
    /// A category of expenses the person made.
    #[schema(format = "uuid")]
    id: Option<String>,
}

impl BudgetCategory {
    pub(super) fn read(&self, refusals: &mut Refusals) -> Option<budget::BudgetCategory> {
        match (self.code.as_deref(), self.id.as_deref()) {
            (Some(code), None) => {
                let category = refusals.code("category.code", code);
                category.map(budget::BudgetCategory::Default)
            }
            (None, Some(id)) => {
                let id = refusals.read("category.id", CategoryId::parse(id), IS_NOT_VALID);
                id.map(budget::BudgetCategory::Own)
            }
            (Some(_), Some(_)) | (None, None) => {
                refusals.refuse("category", IS_NOT_VALID);
                None
            }
        }
    }
}

impl From<budget::BudgetCategory> for BudgetCategory {
    fn from(category: budget::BudgetCategory) -> Self {
        let (code, id) = match category {
            budget::BudgetCategory::Default(category) => (Some(category.code().to_owned()), None),
            budget::BudgetCategory::Own(id) => (None, Some(id.to_string())),
        };
        Self { code, id }
    }
}
