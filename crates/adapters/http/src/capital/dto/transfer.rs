//! `Transfer`, `Transfers`, `TransferRecorded` and `TransferDeleted`: the money a person moves
//! between their accounts, as its routes answer it.

use barras_capital::domain::transfer;
use barras_kernel::Page;
use serde::Serialize;
use utoipa::ToSchema;

use super::Account;
use crate::timestamp::Timestamp;

/// Money moved from one account of the person's to another: neither income nor expense.
// No `Debug`: it holds what a person moved, and what they wrote about it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Transfer {
    /// The id by which the transfer is deleted.
    #[schema(format = "uuid")]
    id: String,
    /// The account the money left. This one or the other may be archived since: `GET
    /// /api/v1/accounts` no longer holds it, and the transfer can no longer be deleted.
    #[schema(format = "uuid")]
    from_account_id: String,
    /// The account the money reached.
    #[schema(format = "uuid")]
    to_account_id: String,
    /// How much left, above zero, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    sent: String,
    /// The currency of `sent`, that of the account it left.
    #[schema(pattern = "^[A-Z]{3}$")]
    sent_currency: String,
    /// How much arrived, above zero, as a decimal string with two places: the same as `sent` when
    /// both accounts are in one currency.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    received: String,
    /// The currency of `received`, that of the account it reached.
    #[schema(pattern = "^[A-Z]{3}$")]
    received_currency: String,
    /// When it happened, in UTC, to the millisecond.
    #[schema(value_type = String, format = DateTime)]
    occurred_at: Timestamp,
    /// What the person wrote about it; `null` when nothing.
    note: Option<String>,
}

/// A page of the person's transfers, newest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Transfers {
    items: Vec<Transfer>,
    /// What `after` takes to read the next page; `null` on the last.
    next: Option<String>,
}

/// The transfer, as the list now gives it, and both accounts.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TransferRecorded {
    transfer: Transfer,
    /// The account the money left, with its balance after it.
    from: Account,
    /// The account the money reached, with its balance after it.
    to: Account,
}

/// Both accounts of a transfer that is gone.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TransferDeleted {
    /// The account the money had left, with its balance without the transfer.
    from: Account,
    /// The account the money had reached, with its balance without the transfer.
    to: Account,
}

impl From<transfer::Transfer> for Transfer {
    fn from(transfer: transfer::Transfer) -> Self {
        let money = transfer.money;
        Self {
            id: transfer.id.to_string(),
            from_account_id: money.accounts.from().to_string(),
            to_account_id: money.accounts.to().to_string(),
            sent: money.sent.amount().to_string(),
            sent_currency: transfer.sent_currency.as_str().to_owned(),
            received: money.received.amount().to_string(),
            received_currency: transfer.received_currency.as_str().to_owned(),
            occurred_at: transfer.occurred_at.into(),
            note: transfer.note.map(|note| note.as_str().to_owned()),
        }
    }
}

impl From<Page<transfer::Transfer>> for Transfers {
    fn from(page: Page<transfer::Transfer>) -> Self {
        let page = page.map(Transfer::from);
        Self {
            items: page.items,
            next: page.next.map(|next| next.as_str().to_owned()),
        }
    }
}

impl From<transfer::Transferred> for TransferRecorded {
    fn from(done: transfer::Transferred) -> Self {
        Self {
            transfer: done.transfer.into(),
            from: done.sides.from.into(),
            to: done.sides.to.into(),
        }
    }
}

impl From<transfer::TransferSides> for TransferDeleted {
    fn from(sides: transfer::TransferSides) -> Self {
        Self {
            from: sides.from.into(),
            to: sides.to.into(),
        }
    }
}
