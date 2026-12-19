//! `Movement`, `Movements` and `MovementRecorded`: an investment's movements as their routes
//! answer them.

use barras_capital::domain::movement::{self, MovementFigures};
use barras_capital::ports::Recorded;
use barras_kernel::Page;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::Investment;
use crate::timestamp::Timestamp;

/// A movement of an investment. Its kind says which figures it carries: `buy` and `sell` a
/// quantity and a unit price, `price_update` a unit price, and any other an amount. The figures
/// it does not carry are `null`.
// No `Debug`: it holds what a person bought, sold or saved.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Movement {
    /// The id by which the movement is deleted.
    #[schema(format = "uuid")]
    id: String,
    /// `buy`, `sell`, `price_update`, `dividend`, `deposit`, `withdrawal` or `interest`.
    kind: String,
    /// When it happened, in UTC, to the millisecond.
    #[schema(value_type = String, format = DateTime)]
    occurred_at: Timestamp,
    /// How much was bought or sold, above zero.
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$")]
    quantity: Option<String>,
    /// The price of one unit, 0 or more.
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$")]
    unit_price: Option<String>,
    /// The money moved, above zero, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: Option<String>,
}

/// A page of an investment's movements, newest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Movements {
    items: Vec<Movement>,
    /// What `after` takes to read the next page; `null` on the last.
    next: Option<String>,
}

/// The movement recorded, as the list now gives it, and its investment with the figures that
/// follow.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MovementRecorded {
    movement: Movement,
    investment: Investment,
}

impl From<movement::Movement> for Movement {
    fn from(movement: movement::Movement) -> Self {
        let (quantity, unit_price, amount) = match movement.figures() {
            MovementFigures::Trade {
                quantity,
                unit_price,
            } => (Some(quantity), Some(unit_price), None),
            MovementFigures::Price { unit_price } => (None, Some(unit_price), None),
            MovementFigures::Cash { amount } => (None, None, Some(amount)),
        };
        Self {
            id: movement.id().to_string(),
            kind: movement.kind().code().to_owned(),
            occurred_at: movement.occurred_at().into(),
            quantity: quantity.map(|quantity| quantity.decimal().to_string()),
            unit_price: unit_price.map(|price| price.decimal().to_string()),
            amount: amount.map(|amount| amount.amount().to_string()),
        }
    }
}

impl From<Page<movement::Movement>> for Movements {
    fn from(page: Page<movement::Movement>) -> Self {
        let page = page.map(Movement::from);
        Self {
            items: page.items,
            next: page.next.map(|next| next.as_str().to_owned()),
        }
    }
}

impl From<Recorded> for MovementRecorded {
    fn from(recorded: Recorded) -> Self {
        Self {
            movement: recorded.movement.into(),
            investment: recorded.investment.into(),
        }
    }
}
