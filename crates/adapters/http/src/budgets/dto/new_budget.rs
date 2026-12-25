//! `NewBudget`: the body of `POST /api/v1/budgets`.

use barras_budgets::application::CreateBudgetInput;
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::category::BudgetCategory;
use super::limit;
use crate::error::ApiError;
use crate::refusals::Refusals;

/// A new limit for each month or each week.
// No `Debug`: it holds what a person means to spend. Each required field is read as an `Option`, so
// that one missing is refused beside the others.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewBudget {
    /// The category of expenses it is on; `null` or left out for all expenses together.
    #[garde(skip)]
    category: Option<BudgetCategory>,
    /// `month`, or `week` for one from Monday to Sunday.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    period: Option<String>,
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

impl NewBudget {
    pub(crate) fn into_input(self, user: UserId) -> Result<CreateBudgetInput, ApiError> {
        let mut refusals = Refusals::default();
        let category =
            refusals.optional(self.category, |refusals, category| category.read(refusals));
        let period = refusals.require("period", self.period.as_deref());
        let period = period.and_then(|code| refusals.code("period", code));
        let limit = limit(
            &mut refusals,
            self.limit.as_deref(),
            self.currency.as_deref(),
        );
        let ((category, period), (limit, currency)) =
            refusals.finish(category.zip(period).zip(limit))?;
        Ok(CreateBudgetInput {
            user,
            category,
            period,
            limit,
            currency,
        })
    }
}
