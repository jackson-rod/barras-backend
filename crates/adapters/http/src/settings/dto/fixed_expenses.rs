//! `OnboardingFixedExpenses`: onboarding's fifth step, the person's fixed monthly expenses.

use barras_settings::domain::expense_kind::ExpenseKind;
use barras_settings::domain::fixed_expenses::{FixedExpenses, FixedExpensesError};
use barras_settings::domain::step::StepAnswer;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{codes, currency_code};
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// What a person pays every month whatever happens, and its total. Every field `null` or left
/// out skips the step; once any is sent, all three are required.
#[derive(Deserialize, Serialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnboardingFixedExpenses {
    /// Codes of `expenseKinds` in `GET /api/v1/options`, none twice; empty when the person
    /// names none.
    #[garde(skip)]
    #[schema(max_items = 11)]
    kinds: Option<Vec<String>>,
    /// A code of `currencies` in `GET /api/v1/options`.
    #[garde(skip)]
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: Option<String>,
    /// The total a month, above zero, as a decimal string with at most two places.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$")]
    monthly_total: Option<String>,
}

impl OnboardingFixedExpenses {
    pub(crate) fn into_answer(self) -> Result<StepAnswer, ApiError> {
        if self.kinds.is_none() && self.currency.is_none() && self.monthly_total.is_none() {
            return Ok(StepAnswer::FixedExpenses(None));
        }
        let mut refusals = Refusals::default();
        let kinds = refusals
            .require("kinds", self.kinds)
            .and_then(|sent| refusals.picks::<ExpenseKind>("kinds", &sent));
        let currency = refusals
            .require("currency", self.currency)
            .and_then(|code| refusals.currency("currency", &code));
        let total = refusals
            .require("monthlyTotal", self.monthly_total)
            .and_then(|total| refusals.amount("monthlyTotal", &total));
        let ((kinds, currency), total) = refusals.finish(kinds.zip(currency).zip(total))?;
        let expenses = FixedExpenses::new(kinds, currency, total).map_err(refused)?;
        Ok(StepAnswer::FixedExpenses(Some(expenses)))
    }
}

/// The field a rule of the fixed expenses names.
fn refused(error: FixedExpensesError) -> ApiError {
    let key = match error {
        FixedExpensesError::TotalNotPositive => "monthlyTotal",
    };
    let mut refusals = Refusals::default();
    refusals.refuse(key, IS_NOT_VALID);
    refusals.into_error()
}

impl From<Option<FixedExpenses>> for OnboardingFixedExpenses {
    fn from(expenses: Option<FixedExpenses>) -> Self {
        Self {
            kinds: expenses
                .as_ref()
                .map(|expenses| codes(expenses.kinds().as_slice())),
            currency: expenses
                .as_ref()
                .map(|expenses| currency_code(expenses.currency())),
            monthly_total: expenses.map(|expenses| expenses.total().to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use axum::response::IntoResponse;
    use serde_json::{Value, json};

    use super::*;

    // The body refuses a total not above zero before the domain sees it, so only this test
    // reaches the domain's rule.
    #[tokio::test]
    async fn the_rule_of_the_total_names_its_field() {
        let response = refused(FixedExpensesError::TotalNotPositive).into_response();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();

        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["error"]["fields"],
            json!({ "monthlyTotal": ["is not valid"] })
        );
    }
}
