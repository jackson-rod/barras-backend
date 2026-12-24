//! `Holding`: an account or an investment, as Home's route answers it.

use barras_capital::domain::change::Percent;
use barras_capital::domain::dashboard_holding::{self, HoldingId};
use barras_capital::domain::periods::Periods;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::investment::valued_by;
use crate::timestamp::Timestamp;

/// Something the person holds: an account or an investment, in its own currency.
// No `Debug`: it holds the name a person wrote and what they hold.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Holding {
    /// The id of the account or of the investment.
    #[schema(format = "uuid")]
    id: String,
    /// What it is: `account` or `investment`.
    holding: String,
    /// The name the person gave it.
    name: String,
    /// `crypto`, `stocks` or `bank`: an account is always `bank`.
    class: String,
    /// A code of `institutions` in `GET /api/v1/options`: where it is held. `null` for cash.
    institution: Option<String>,
    /// The currency of its value.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// An account's balance, which may be below zero, or an investment's value, 0 or more, as a
    /// decimal string with two places.
    #[schema(pattern = r"^-?[0-9]{1,18}\.[0-9]{2}$")]
    value: String,
    /// What gives its value: `market`, the latest quote, less than 7 days old, of the instrument
    /// an investment follows; or `entered`, what the person wrote: an investment's movements, or
    /// an account's balance, which is always `entered`.
    valued_by: String,
    /// When the quote that gives its value is of; `null` when `valuedBy` is `entered`.
    #[schema(value_type = Option<String>, format = DateTime)]
    quote_at: Option<Timestamp>,
    /// How much of the thing an investment holds, 0 or more; of a `bank`, its balance. `null`
    /// for an account.
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$")]
    quantity: Option<String>,
    /// `null` for an account, which has no price.
    change: Option<PriceChange>,
}

/// How much an investment's unit price changed since the end of an earlier day, in its own
/// currency and as a percent with two places: what was bought or sold never shows in it. A period
/// is `null` when the investment had no price by then, or one of 0, and always for a `bank`. When
/// `valuedBy` is `market` it is the change of the market price, since the instrument's last hourly
/// close of that day in Bogotá, or, without one, since the price the investment had by then.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PriceChange {
    /// Since yesterday.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    one_day: Option<String>,
    /// Since 7 days ago.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    seven_days: Option<String>,
    /// Since 30 days ago.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    thirty_days: Option<String>,
}

impl From<dashboard_holding::Holding> for Holding {
    fn from(holding: dashboard_holding::Holding) -> Self {
        let kind = match holding.id {
            HoldingId::Account(_) => "account",
            HoldingId::Investment(_) => "investment",
        };
        Self {
            id: holding.id.to_string(),
            holding: kind.to_owned(),
            name: holding.name.as_str().to_owned(),
            class: holding.class.code().to_owned(),
            institution: holding.institution.map(|code| code.code().to_owned()),
            currency: holding.currency.as_str().to_owned(),
            value: holding.value.amount().to_string(),
            valued_by: valued_by(holding.quote_at),
            quote_at: holding.quote_at.map(Timestamp::from),
            quantity: holding.quantity.map(|held| held.decimal().to_string()),
            change: holding.change.map(PriceChange::from),
        }
    }
}

impl From<Periods<Option<Percent>>> for PriceChange {
    fn from(change: Periods<Option<Percent>>) -> Self {
        let Periods {
            one_day,
            seven_days,
            thirty_days,
        } = change.map(|percent| percent.map(|percent| percent.decimal().to_string()));
        Self {
            one_day,
            seven_days,
            thirty_days,
        }
    }
}
