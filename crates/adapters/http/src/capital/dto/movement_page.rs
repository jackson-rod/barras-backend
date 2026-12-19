//! `MovementPage`: the query of `GET /api/v1/investments/{id}/movements`.

use barras_capital::application::ListMovementsInput;
use barras_capital::domain::investment::InvestmentId;
use barras_capital::domain::movement_key::MovementKey;
use barras_kernel::{PageLimit, UserId};
use garde::Validate;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Which page of an investment's movements to read. The handler documents each parameter.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MovementPage {
    // Judged beside `after`, not by a garde rule, which would answer before it.
    #[garde(skip)]
    limit: Option<u32>,
    #[garde(skip)]
    after: Option<String>,
}

impl MovementPage {
    pub(crate) fn into_input(
        self,
        user: UserId,
        investment: InvestmentId,
    ) -> Result<ListMovementsInput, ApiError> {
        let mut refusals = Refusals::default();
        let limit = refusals.optional(self.limit, |refusals, limit| {
            refusals.read("limit", PageLimit::new(*limit), IS_NOT_VALID)
        });
        let after = refusals.optional(self.after, |refusals, after| {
            refusals.read("after", MovementKey::decode(after), IS_NOT_VALID)
        });
        let (limit, after) = refusals.finish(limit.zip(after))?;
        Ok(ListMovementsInput {
            user,
            investment,
            limit: limit.unwrap_or(PageLimit::DEFAULT),
            after,
        })
    }
}
