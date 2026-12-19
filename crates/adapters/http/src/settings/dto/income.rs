//! `OnboardingIncome`: onboarding's fourth step, the person's monthly income.

use barras_settings::domain::income::{Income, IncomeError};
use barras_settings::domain::step::StepAnswer;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::currency_code;
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// A person's monthly income: the net, and the gross when they give it. Every field `null` or
/// left out skips the step; once any is sent, the currency and the net are required.
#[derive(Deserialize, Serialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnboardingIncome {
    /// A code of `currencies` in `GET /api/v1/options`.
    #[garde(skip)]
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: Option<String>,
    /// The net income a month, above zero, as a decimal string with at most two places.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$")]
    net: Option<String>,
    /// The gross income a month, at least the net, in the same form.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$")]
    gross: Option<String>,
}

impl OnboardingIncome {
    pub(crate) fn into_answer(self) -> Result<StepAnswer, ApiError> {
        if self.currency.is_none() && self.net.is_none() && self.gross.is_none() {
            return Ok(StepAnswer::Income(None));
        }
        let mut refusals = Refusals::default();
        let currency = refusals
            .require("currency", self.currency)
            .and_then(|code| refusals.currency("currency", &code));
        let net = refusals
            .require("net", self.net)
            .and_then(|net| refusals.amount("net", &net));
        let gross = refusals.optional(self.gross, |refusals, gross| {
            refusals.amount("gross", gross)
        });
        let ((currency, net), gross) = refusals.finish(currency.zip(net).zip(gross))?;
        let income = Income::new(currency, net, gross).map_err(refused)?;
        Ok(StepAnswer::Income(Some(income)))
    }
}

/// The field an income's rule names.
fn refused(error: IncomeError) -> ApiError {
    let key = match error {
        IncomeError::NetNotPositive => "net",
        IncomeError::GrossBelowNet => "gross",
    };
    let mut refusals = Refusals::default();
    refusals.refuse(key, IS_NOT_VALID);
    refusals.into_error()
}

impl From<Option<Income>> for OnboardingIncome {
    fn from(income: Option<Income>) -> Self {
        Self {
            currency: income.map(|income| currency_code(income.currency())),
            net: income.map(|income| income.net().to_string()),
            gross: income
                .and_then(Income::gross)
                .map(|gross| gross.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use axum::response::IntoResponse;
    use serde_json::{Value, json};

    use super::*;

    async fn fields(error: ApiError) -> Value {
        let body = to_bytes(error.into_response().into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice::<Value>(&body).unwrap()["error"]["fields"].clone()
    }

    // The body refuses an amount not above zero before the domain sees it, so only this test
    // reaches the net's own rule.
    #[tokio::test]
    async fn each_rule_of_an_income_names_its_field() {
        assert_eq!(
            fields(refused(IncomeError::NetNotPositive)).await,
            json!({ "net": ["is not valid"] })
        );
        assert_eq!(
            fields(refused(IncomeError::GrossBelowNet)).await,
            json!({ "gross": ["is not valid"] })
        );
    }
}
