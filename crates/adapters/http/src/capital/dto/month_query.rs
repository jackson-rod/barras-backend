//! `MonthQuery`: the query of `GET /api/v1/months`.

use barras_capital::application::GetMonthInput;
use barras_kernel::{Month, Principal};
use garde::Validate;
use serde::Deserialize;

use super::required;
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Which month to read. The handler documents it.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MonthQuery {
    #[garde(skip)]
    month: Option<String>,
}

impl MonthQuery {
    pub(crate) fn into_input(self, asker: &Principal) -> Result<GetMonthInput, ApiError> {
        let mut refusals = Refusals::default();
        let month = required(
            &mut refusals,
            "month",
            self.month.as_deref(),
            |refusals, key, text| refusals.read(key, Month::parse(text), IS_NOT_VALID),
        );
        let input = month.map(|month| GetMonthInput {
            user: asker.user_id,
            month,
            entitlements: asker.entitlements,
        });
        refusals.finish(input)
    }
}
