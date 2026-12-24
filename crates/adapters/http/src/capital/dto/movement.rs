//! `Movement`, `Movements`, `MovementRecorded` and `MovementDeleted`: an investment's movements as their routes
//! answer them.

use barras_capital::domain::movement::{self, MovementFigures};
use barras_capital::ports::{Recorded, Unrecorded};
use barras_kernel::Page;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::{Account, Investment};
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
    /// The account its money came out of, for a `buy` or a `deposit`, or went into, for a `sell` or a
    /// `withdrawal`; `null` when the person named none.
    account: Option<MovementAccount>,
}

/// The account of a movement, and what the movement moved there.
// No `Debug`, for the reason `Movement` gives.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MovementAccount {
    /// The account, which may be archived since: `GET /api/v1/accounts` no longer holds it.
    #[schema(format = "uuid")]
    id: String,
    /// What it took from the account or brought to it, 0 or more, in the account's currency, as a
    /// decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: String,
}

/// A page of an investment's movements, newest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Movements {
    items: Vec<Movement>,
    /// What `after` takes to read the next page; `null` on the last.
    next: Option<String>,
}

/// The movement recorded, as the list now gives it, its investment with the figures that follow,
/// and the account it names.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MovementRecorded {
    movement: Movement,
    investment: Investment,
    /// The account, with its balance after the movement; `null` when it names none.
    account: Option<Account>,
}

/// What a deleted movement had moved, without it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MovementDeleted {
    investment: Investment,
    /// The account the movement had named, with its balance without it: 0 still for one archived
    /// since, which `GET /api/v1/accounts` does not hold. `null` when it had named none.
    account: Option<Account>,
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
            account: movement.account().map(|moved| MovementAccount {
                id: moved.id.to_string(),
                amount: moved.amount.amount().to_string(),
            }),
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
            account: recorded.account.map(Account::from),
        }
    }
}

impl From<Unrecorded> for MovementDeleted {
    fn from(left: Unrecorded) -> Self {
        Self {
            investment: left.investment.into(),
            account: left.account.map(Account::from),
        }
    }
}
