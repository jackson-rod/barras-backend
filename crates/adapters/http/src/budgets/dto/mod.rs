//! The bodies of the routes of budgets and of their answers. A body reads each field as it travels
//! and checks it by hand through `Refusals`, as those of capital do, so that one
//! `VALIDATION_FAILED` names every field at once.

mod attribution;
mod budget;
mod budget_update;
mod category;
mod new_budget;
mod start;

use barras_budgets::domain::limit::Limit;
use barras_kernel::Currency;

pub(super) use budget::{Budget, Budgets};
pub(super) use budget_update::BudgetUpdate;
pub(super) use new_budget::NewBudget;
pub(super) use start::BudgetStart;

use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// The limit and its currency, which a create and an update take alike.
fn limit(
    refusals: &mut Refusals,
    limit: Option<&str>,
    currency: Option<&str>,
) -> Option<(Limit, Currency)> {
    let limit = refusals.require("limit", limit).and_then(|limit| {
        let amount = refusals.amount("limit", limit)?;
        refusals.read("limit", Limit::new(amount), IS_NOT_VALID)
    });
    let currency = refusals.require("currency", currency);
    let currency = currency.and_then(|code| refusals.currency("currency", code));
    limit.zip(currency)
}
