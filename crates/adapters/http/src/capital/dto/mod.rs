//! The bodies of the routes of accounts and of their answers (BAR-23 plan S7). A body reads each
//! field as it travels and checks it by hand through `Refusals`, so that one `VALIDATION_FAILED`
//! names every field at once, the rule between a new account's kind and its institution
//! included. No garde rule holds them.

mod account;
mod account_update;
mod new_account;

use barras_capital::domain::account_name::AccountName;
use barras_capital::domain::balance::Balance;
use barras_kernel::{Institution, Money};

pub(super) use account::{Account, Accounts};
pub(super) use account_update::AccountUpdate;
pub(super) use new_account::NewAccount;

use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// The name a person wrote, by its rule.
fn name(refusals: &mut Refusals, name: &str) -> Option<AccountName> {
    refusals.read("name", AccountName::parse(name), IS_NOT_VALID)
}

/// An institution of the catalog, or none when the field is `null` or left out.
fn institution(refusals: &mut Refusals, code: Option<String>) -> Option<Option<Institution>> {
    refusals.optional(code, |refusals, code| {
        refusals.code::<Institution>("institution", code)
    })
}

/// A balance: an amount in the wire form of money, 0 included, which `Refusals::amount`
/// refuses, since an income or an expense is above zero. It carries no sign, as the document's
/// pattern says: the wire form takes one, and reads `-0` as 0.
fn balance(refusals: &mut Refusals, amount: &str) -> Option<Balance> {
    let balance = Some(amount)
        .filter(|amount| !amount.starts_with('-'))
        .and_then(|amount| Money::parse_amount(amount).ok())
        .and_then(|amount| Balance::new(amount).ok());
    refusals.read("balance", balance.ok_or(()), IS_NOT_VALID)
}
