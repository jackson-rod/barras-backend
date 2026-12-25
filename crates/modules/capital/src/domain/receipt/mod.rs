//! The rules that read a receipt: from the lines of text the phone found on its photo, who was paid,
//! when and how much (BAR-43 spec §3.10; BAR-49 plan R8; ADR-0057). They read no clock and no store,
//! and what they cannot tell stays `None`, never a guess.
//!
//! The lines may hold anything of a person, and a panic's message is logged: no rule here indexes or
//! cuts a text by its bytes, and no type that holds one has a `Debug` that shows it.

mod currency;
mod date;
mod line;
mod merchant;
mod money;
mod rows;
mod straight;
#[cfg(test)]
mod tests;
mod time_of_day;
mod token;
mod total;
mod written_date;

pub use line::{Corners, CornersNotValid, LineText, LineTextNotValid, ReceiptLine};

use crate::domain::draft::{ReadKind, ReadParts};
use crate::domain::transaction_kind::TransactionKind;

/// The most lines a receipt is read from.
pub const MOST_LINES: usize = 300;

/// What the receipt of `lines` says, in whatever order they come and whichever
/// way the photo is turned: an expense, with each part the
/// rules could tell. `None` when it is unreadable, with neither a total nor a date.
pub fn read_receipt(lines: &[ReceiptLine]) -> Option<ReadParts> {
    let rows = rows::rows_of(lines);
    let total = total::total_of(&rows);
    let occurred_at = date::occurred_at(&rows);
    if total.is_none() && occurred_at.is_none() {
        return None;
    }
    Some(ReadParts {
        kind: Some(ReadKind::Kind(TransactionKind::Expense)),
        currency: currency::currency_of(&rows, total.as_ref()),
        amount: total.map(|total| total.amount),
        occurred_at,
        merchant: merchant::merchant_of(&rows),
    })
}
