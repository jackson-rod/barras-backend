//! `InvestmentUpdate`: the body of `PUT /api/v1/investments/{id}`.

use barras_capital::application::UpdateInvestmentInput;
use barras_capital::domain::investment::InvestmentId;
use barras_kernel::{Institution, UserId};
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::name;
use crate::error::ApiError;
use crate::refusals::Refusals;

/// What a person may change of an investment by hand, the whole of it. Its figures change by its
/// movements alone.
// No `Debug`: it holds the name a person wrote.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InvestmentUpdate {
    /// 1 to 64 characters, counted once the white space at both ends is trimmed.
    #[garde(skip)]
    #[schema(min_length = 1, max_length = 64)]
    name: String,
    /// A code of `institutions` in `GET /api/v1/options`: where it is held. Any goes with any
    /// class.
    #[garde(skip)]
    institution: String,
}

impl InvestmentUpdate {
    pub(crate) fn into_input(
        self,
        user: UserId,
        id: InvestmentId,
    ) -> Result<UpdateInvestmentInput, ApiError> {
        let mut refusals = Refusals::default();
        let name = name(&mut refusals, &self.name);
        let institution = refusals.code::<Institution>("institution", &self.institution);
        let (name, institution) = refusals.finish(name.zip(institution))?;
        Ok(UpdateInvestmentInput {
            user,
            id,
            name,
            institution,
        })
    }
}
