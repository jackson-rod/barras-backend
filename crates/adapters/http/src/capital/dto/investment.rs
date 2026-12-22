//! `Investment` and `Investments`: an investment as the routes of investments answer it.

use barras_capital::domain::investment;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

/// One of the signed-in person's investments. Its figures follow from its movements.
// No `Debug`: it holds the name a person wrote and what they hold.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Investment {
    /// The id by which the investment is changed and archived, and its movements are reached.
    #[schema(format = "uuid")]
    id: String,
    /// The name the person gave it.
    name: String,
    /// What it is: `crypto`, `stocks` or `bank`, a product of a bank. It never changes.
    class: String,
    /// A code of `institutions` in `GET /api/v1/options`: where it is held.
    institution: String,
    /// The currency of its prices and its value. It never changes.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// The id of the instrument of `GET /api/v1/instruments` it follows, which may since have
    /// been delisted; `null` when it follows none.
    #[schema(format = "uuid")]
    instrument_id: Option<String>,
    /// How much of the thing is held, 0 or more; of a `bank`, its balance.
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$")]
    quantity: String,
    /// The unit price of its latest movement that carries one, 0 or more; of a `bank`, 1.
    /// `null` while it has no such movement.
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$")]
    last_price: Option<String>,
    /// The quantity at the last price, 0 or more, as a decimal string with two places. `0.00`
    /// while there is no last price.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    value: String,
}

/// The signed-in person's investments that are not archived, oldest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Investments {
    investments: Vec<Investment>,
}

impl From<investment::Investment> for Investment {
    fn from(investment: investment::Investment) -> Self {
        Self {
            id: investment.id.to_string(),
            name: investment.name.as_str().to_owned(),
            class: investment.class.code().to_owned(),
            institution: investment.institution.code().to_owned(),
            currency: investment.currency.as_str().to_owned(),
            instrument_id: investment.instrument.map(|id| id.to_string()),
            quantity: investment.quantity.decimal().to_string(),
            last_price: investment
                .last_price
                .map(|price| price.decimal().to_string()),
            value: investment.value.amount().to_string(),
        }
    }
}

impl From<Vec<investment::Investment>> for Investments {
    fn from(investments: Vec<investment::Investment>) -> Self {
        Self {
            investments: investments.into_iter().map(Investment::from).collect(),
        }
    }
}
