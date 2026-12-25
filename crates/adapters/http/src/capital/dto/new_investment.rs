//! `NewInvestment`: the body of `POST /api/v1/investments`.

use barras_capital::application::CreateInvestmentInput;
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::investment::InvestmentId;
use barras_kernel::{Institution, UserId};
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{instrument, name, record_id};
use crate::error::ApiError;
use crate::refusals::Refusals;

/// A new investment, which holds nothing until a movement says so.
// No `Debug`: it holds the name a person wrote.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewInvestment {
    /// The investment's id, a UUID version 7 the app makes once and sends on every try.
    #[garde(skip)]
    #[schema(format = "uuid")]
    id: String,
    /// 1 to 64 characters, counted once the white space at both ends is trimmed.
    #[garde(skip)]
    #[schema(min_length = 1, max_length = 64)]
    name: String,
    /// What it is: `crypto`, `stocks` or `bank`, a product of a bank. It decides the kinds of
    /// movement it takes.
    #[garde(skip)]
    class: String,
    /// A code of `institutions` in `GET /api/v1/options`: where it is held. Any goes with any
    /// class.
    #[garde(skip)]
    institution: String,
    /// A code of `currencies` in `GET /api/v1/options`: that of its prices and its value.
    #[garde(skip)]
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// The id of an instrument in `GET /api/v1/instruments` that it follows: of its class, never
    /// `bank`, and of its currency. `null` or left out for none.
    #[garde(skip)]
    #[schema(format = "uuid")]
    instrument_id: Option<String>,
}

impl NewInvestment {
    pub(crate) fn into_input(self, user: UserId) -> Result<CreateInvestmentInput, ApiError> {
        let mut refusals = Refusals::default();
        let id = record_id(&mut refusals, "id", &self.id);
        let name = name(&mut refusals, &self.name);
        let class = refusals.code::<AssetClass>("class", &self.class);
        let institution = refusals.code::<Institution>("institution", &self.institution);
        let currency = refusals.currency("currency", &self.currency);
        let instrument = instrument(&mut refusals, self.instrument_id);
        let (((((id, name), class), institution), currency), instrument) = refusals.finish(
            id.zip(name)
                .zip(class)
                .zip(institution)
                .zip(currency)
                .zip(instrument),
        )?;
        Ok(CreateInvestmentInput {
            user,
            id: InvestmentId::from_uuid(id.as_uuid()),
            name,
            class,
            institution,
            currency,
            instrument,
        })
    }
}
