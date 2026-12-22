//! `InvestmentUpdate`: the body of `PUT /api/v1/investments/{id}`.

use barras_capital::application::UpdateInvestmentInput;
use barras_capital::domain::investment::InvestmentId;
use barras_kernel::{Institution, UserId};
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{instrument, name};
use crate::error::ApiError;
use crate::refusals::Refusals;

/// What a person may change of an investment by hand, the whole of it, so an update that leaves
/// out its instrument unlinks it. Its figures change by its movements alone.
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
    /// The id of an instrument in `GET /api/v1/instruments` that it follows: of its class, never
    /// `bank`, and of its currency; the one it follows already is kept though the catalog no
    /// longer lists it. `null` or left out for none.
    #[garde(skip)]
    #[schema(format = "uuid")]
    instrument_id: Option<String>,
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
        let instrument = instrument(&mut refusals, self.instrument_id);
        let ((name, institution), instrument) =
            refusals.finish(name.zip(institution).zip(instrument))?;
        Ok(UpdateInvestmentInput {
            user,
            id,
            name,
            institution,
            instrument,
        })
    }
}
