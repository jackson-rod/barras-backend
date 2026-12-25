//! The bodies of the routes of capital and of their answers (BAR-23 plan S7, BAR-24 plan S9,
//! BAR-26 plan S6). A body reads each field as it travels and checks it by hand through
//! `Refusals`, so that one `VALIDATION_FAILED` names every field at once, the rules between two
//! fields included: a new account's kind and its institution, a new movement's kind and its
//! figures. No garde rule holds them.

mod account;
mod account_update;
mod activity;
mod attribution;
mod capital_figure;
mod category;
mod category_update;
mod dashboard;
mod dashboard_holding;
mod draft;
mod draft_page;
mod investment;
mod investment_update;
mod month_query;
mod month_summary;
mod movement;
mod movement_page;
mod new_account;
mod new_category;
mod new_investment;
mod new_movement;
mod new_receipt;
mod new_transfer;
mod transaction;
mod transaction_details;
mod transaction_page;
mod transfer;
mod transfer_page;

use barras_capital::domain::amount::Amount;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::claim::ClaimId;
use barras_capital::domain::name::Name;
use barras_kernel::{Institution, InstrumentId, Money};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub(super) use account::{Account, Accounts};
pub(super) use account_update::AccountUpdate;
pub(super) use category::{Categories, Category};
pub(super) use category_update::CategoryUpdate;
pub(super) use dashboard::Dashboard;
pub(super) use draft::{Draft, Drafts};
pub(super) use draft_page::DraftPage;
pub(super) use investment::{Investment, Investments};
pub(super) use investment_update::InvestmentUpdate;
pub(super) use month_query::MonthQuery;
pub(super) use month_summary::MonthSummary;
pub(super) use movement::{MovementDeleted, MovementRecorded, Movements};
pub(super) use movement_page::MovementPage;
pub(super) use new_account::NewAccount;
pub(super) use new_category::NewCategory;
pub(super) use new_investment::NewInvestment;
pub(super) use new_movement::NewMovement;
pub(super) use new_receipt::NewReceipt;
pub(super) use new_transfer::NewTransfer;
pub(super) use transaction::{TransactionRecorded, Transactions};
pub(super) use transaction_details::{NewTransaction, TransactionDetails};
pub(super) use transaction_page::TransactionPage;
pub(super) use transfer::{TransferDeleted, TransferRecorded, Transfers};
pub(super) use transfer_page::TransferPage;

use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// The name a person wrote, by its rule.
fn name(refusals: &mut Refusals, name: &str) -> Option<Name> {
    refusals.read("name", Name::parse(name), IS_NOT_VALID)
}

/// An institution of the catalog, or none when the field is `null` or left out.
fn institution(refusals: &mut Refusals, code: Option<String>) -> Option<Option<Institution>> {
    refusals.optional(code, |refusals, code| {
        refusals.code::<Institution>("institution", code)
    })
}

/// The instrument of the catalog an investment is to follow, in the canonical form of a UUID, or
/// none when the field is `null` or left out (BAR-33 plan R8).
fn instrument(refusals: &mut Refusals, id: Option<String>) -> Option<Option<InstrumentId>> {
    refusals.optional(id, |refusals, id| {
        refusals.read("instrumentId", InstrumentId::parse(id), IS_NOT_VALID)
    })
}

/// A balance written by hand: an amount in the wire form of money, 0 and those below it included,
/// which `Refusals::amount` refuses, since an income or an expense is above zero. Its sign is judged
/// against the account's kind, by a create here and by an update in the module.
fn balance(refusals: &mut Refusals, amount: &str) -> Option<Balance> {
    let balance = Money::parse_amount(amount)
        .ok()
        .and_then(|amount| Balance::new(amount).ok());
    refusals.read("balance", balance.ok_or(()), IS_NOT_VALID)
}

/// A field that must be there, read by `read`.
fn required<T>(
    refusals: &mut Refusals,
    key: &str,
    sent: Option<&str>,
    read: impl FnOnce(&mut Refusals, &str, &str) -> Option<T>,
) -> Option<T> {
    let text = refusals.require(key, sent)?;
    read(refusals, key, text)
}

/// The id the app gives a record it makes, a UUID version 7 in the canonical form (ADR-0056). How
/// old it may be is the module's rule, which spares one claimed already.
fn record_id(refusals: &mut Refusals, key: &str, text: &str) -> Option<ClaimId> {
    let id = ClaimId::parse(text).ok();
    let id = id.filter(|id| id.made_at().is_some());
    refusals.read(key, id.ok_or(()), IS_NOT_VALID)
}

/// An instant in RFC 3339, with its offset.
fn instant(refusals: &mut Refusals, key: &str, text: &str) -> Option<OffsetDateTime> {
    refusals.read(key, OffsetDateTime::parse(text, &Rfc3339), IS_NOT_VALID)
}

/// Money above zero, by the rule of `Amount`.
fn amount(refusals: &mut Refusals, key: &str, text: &str) -> Option<Amount> {
    let amount = refusals.amount(key, text)?;
    refusals.read(key, Amount::new(amount), IS_NOT_VALID)
}
