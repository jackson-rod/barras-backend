//! `TransactionPage`: the query of `GET /api/v1/transactions`.

use barras_capital::application::ListTransactionsInput;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::category::CategoryId;
use barras_capital::domain::category_choice::CategoryFilter;
use barras_capital::domain::transaction::TransactionKey;
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_kernel::{Month, PageLimit, UserId};
use garde::Validate;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::{IS_NOT_ACCEPTED, IS_NOT_VALID};
use crate::refusals::Refusals;

/// Which of the person's transactions to read, and which page. The handler documents each
/// parameter.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TransactionPage {
    // Judged all together, not by garde rules, which would answer before the others.
    #[garde(skip)]
    month: Option<String>,
    #[garde(skip)]
    kind: Option<String>,
    #[garde(skip)]
    category: Option<String>,
    #[garde(skip)]
    account: Option<String>,
    #[garde(skip)]
    limit: Option<u32>,
    #[garde(skip)]
    after: Option<String>,
}

/// An id or a code, which no text is both of: an id holds hyphens and a code none.
fn category(
    refusals: &mut Refusals,
    kind: Option<TransactionKind>,
    text: &str,
) -> Option<CategoryFilter> {
    if let Ok(id) = CategoryId::parse(text) {
        return Some(CategoryFilter::Own(id));
    }
    let code = CategoryFilter::code(kind, text);
    refusals.read("category", code, IS_NOT_ACCEPTED)
}

impl TransactionPage {
    pub(crate) fn into_input(self, user: UserId) -> Result<ListTransactionsInput, ApiError> {
        let mut refusals = Refusals::default();
        let month = refusals.optional(self.month, |refusals, month| {
            refusals.read("month", Month::parse(month), IS_NOT_VALID)
        });
        let kind = refusals.optional(self.kind, |refusals, kind| refusals.code("kind", kind));
        let category = refusals.optional(self.category, |refusals, text| {
            category(refusals, kind.flatten(), text)
        });
        let account = refusals.optional(self.account, |refusals, account| {
            refusals.read("account", AccountId::parse(account), IS_NOT_VALID)
        });
        let limit = refusals.optional(self.limit, |refusals, limit| {
            refusals.read("limit", PageLimit::new(*limit), IS_NOT_VALID)
        });
        let after = refusals.optional(self.after, |refusals, after| {
            refusals.read("after", TransactionKey::decode(after), IS_NOT_VALID)
        });
        let input = month
            .zip(kind)
            .zip(category)
            .zip(account)
            .zip(limit)
            .zip(after)
            .map(
                |(((((month, kind), category), account), limit), after)| ListTransactionsInput {
                    user,
                    month,
                    kind,
                    category,
                    account,
                    limit: limit.unwrap_or(PageLimit::DEFAULT),
                    after,
                },
            );
        refusals.finish(input)
    }
}
