//! `BudgetUpdate`: the body of `PUT /api/v1/budgets/{id}`.

use barras_budgets::application::UpdateBudgetInput;
use barras_budgets::domain::budget::{BudgetChange, BudgetId};
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::limit;
use crate::error::ApiError;
use crate::refusals::Refusals;

/// What a budget becomes. Its category and its period never change: delete it and create another.
// No `Debug`, and `Option`s, for the reasons `NewBudget` gives.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BudgetUpdate {
    /// The most to spend: above zero, as a decimal string with at most two places.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$"
    )]
    limit: Option<String>,
    /// A code of `currencies` in `GET /api/v1/options`.
    #[garde(skip)]
    #[schema(required = true, nullable = false, pattern = "^[A-Z]{3}$")]
    currency: Option<String>,
}

impl BudgetUpdate {
    pub(crate) fn into_input(
        self,
        user: UserId,
        id: BudgetId,
    ) -> Result<UpdateBudgetInput, ApiError> {
        let mut refusals = Refusals::default();
        let limit = limit(
            &mut refusals,
            self.limit.as_deref(),
            self.currency.as_deref(),
        );
        let (limit, currency) = refusals.finish(limit)?;
        let change = BudgetChange { limit, currency };
        Ok(UpdateBudgetInput { user, id, change })
    }
}
