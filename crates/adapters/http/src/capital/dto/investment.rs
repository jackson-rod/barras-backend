//! `Investment` and `Investments`: an investment as the routes of investments answer it.

use barras_capital::application::ListInvestmentsOutput;
use barras_capital::domain::investment;
use barras_capital::domain::valuation::{Valuation, ValuedInvestment};
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use time::OffsetDateTime;
use utoipa::ToSchema;

use super::attribution::CapitalAttribution;
use crate::timestamp::Timestamp;

/// One of the signed-in person's investments. Its quantity and its last price follow from its
/// movements, and so does its value unless the market gives it.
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
    /// 0 or more, as a decimal string with two places: the quantity at the market price of the
    /// instrument it follows when `valuedBy` is `market`; otherwise the quantity at the last
    /// price, `0.00` while there is none.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    value: String,
    /// What gives its value: `market`, the latest quote, less than 7 days old, of the instrument
    /// it follows; or `entered`, its movements. Every write answers `entered`: read the
    /// investments again for the market's value.
    valued_by: String,
    /// When the quote that gives its value is of; `null` when `valuedBy` is `entered`.
    #[schema(value_type = Option<String>, format = DateTime)]
    quote_at: Option<Timestamp>,
}

/// The code of what gives a value, by whether a quote does.
pub(super) fn valued_by(quote_at: Option<OffsetDateTime>) -> String {
    let code = match quote_at {
        Some(_) => "market",
        None => "entered",
    };
    code.to_owned()
}

/// The signed-in person's investments that are not archived, oldest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Investments {
    investments: Vec<Investment>,
    /// Whom the quotes behind the investments whose `valuedBy` is `market` are owed to, each once,
    /// which the screen that shows them must say; empty when there is none.
    sources: Vec<CapitalAttribution>,
}

/// The investment as a write leaves it: at its stored value.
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
            valued_by: valued_by(None),
            quote_at: None,
        }
    }
}

impl From<ValuedInvestment> for Investment {
    fn from(valued: ValuedInvestment) -> Self {
        let entered = Self::from(valued.investment);
        match valued.valuation {
            Valuation::Entered => entered,
            Valuation::Market { value, quote_at } => Self {
                value: value.amount().to_string(),
                valued_by: valued_by(Some(quote_at)),
                quote_at: Some(quote_at.into()),
                ..entered
            },
        }
    }
}

impl From<ListInvestmentsOutput> for Investments {
    fn from(listed: ListInvestmentsOutput) -> Self {
        Self {
            investments: listed.investments.into_iter().map(Into::into).collect(),
            sources: listed.sources.into_iter().map(Into::into).collect(),
        }
    }
}
