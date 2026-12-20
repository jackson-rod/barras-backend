//! `Activity`: a movement with the investment it belongs to, as Home's route answers it.

use barras_capital::domain::activity;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// A movement of the person's latest activity, and the investment it belongs to.
// No `Debug`: it holds what a person bought, sold or saved.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Activity {
    /// The id of the movement.
    #[schema(format = "uuid")]
    id: String,
    /// The id of its investment, which may be archived.
    #[schema(format = "uuid")]
    investment_id: String,
    /// The name of the investment.
    name: String,
    /// The class of the investment: `crypto`, `stocks` or `bank`.
    class: String,
    /// `buy`, `sell`, `dividend`, `deposit`, `withdrawal` or `interest`.
    kind: String,
    /// When it happened, in UTC, to the millisecond.
    #[schema(value_type = String, format = DateTime)]
    occurred_at: Timestamp,
    /// The currency of the investment, and so of `amount`.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// The money moved, 0 or more, as a decimal string with two places: of a `buy` or a `sell`,
    /// the quantity at its unit price. `null` when that is 10^18 or more.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: Option<String>,
    /// How much was bought or sold, above zero. `null` for any other kind.
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$")]
    quantity: Option<String>,
}

impl From<activity::Activity> for Activity {
    fn from(activity: activity::Activity) -> Self {
        let movement = activity.movement;
        Self {
            id: movement.id().to_string(),
            investment_id: activity.investment.to_string(),
            name: activity.name.as_str().to_owned(),
            class: activity.class.code().to_owned(),
            kind: movement.kind().code().to_owned(),
            occurred_at: movement.occurred_at().into(),
            currency: activity.currency.as_str().to_owned(),
            amount: activity.amount().map(|amount| amount.amount().to_string()),
            quantity: activity.quantity().map(|sold| sold.decimal().to_string()),
        }
    }
}
