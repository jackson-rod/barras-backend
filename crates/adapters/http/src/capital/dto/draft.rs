//! `Draft` and `Drafts`: what Barras read and a person has not confirmed, as its routes answer it.

use barras_capital::domain::category_choice::CategoryChoice;
use barras_capital::domain::draft::{self, ReadKind};
use barras_kernel::Page;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::transaction::Transaction;
use super::transaction_details::TransactionCategory;
use crate::timestamp::Timestamp;

/// A transaction that Barras read and the person has not confirmed. It counts in no balance, month
/// or budget. Whatever could not be told is `null`, never a guess.
// No `Debug`: it holds what a person bought, where and when.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Draft {
    /// The id by which the draft is confirmed and discarded.
    #[schema(format = "uuid")]
    id: String,
    /// What it was read from: `receipt`, `statement` or `wallet`.
    source: &'static str,
    /// `ready`, or `unreadable` when too little was read: then all that follows but `createdAt` is
    /// `null`, and the person may still write the transaction whole and confirm it.
    state: &'static str,
    /// The account the person picked, which may be archived since.
    #[schema(format = "uuid")]
    account_id: Option<String>,
    /// `income` or `expense`.
    kind: Option<&'static str>,
    /// How much, above zero, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: Option<String>,
    /// The currency of the amount as it was read, which may not be the account's: the person then
    /// writes the amount in the account's.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: Option<String>,
    /// The category proposed, which may be archived since.
    category: Option<TransactionCategory>,
    /// When it happened, in UTC, to the millisecond.
    #[schema(value_type = Option<String>, format = DateTime)]
    occurred_at: Option<Timestamp>,
    /// Who was paid, as it was printed: at most 64 characters.
    merchant: Option<String>,
    /// A transaction the person has already that may be this one: of the same amount and currency,
    /// at most 3 days apart, in the draft's account, or in any when it has none.
    possible_duplicate: Option<Transaction>,
    /// When it was read, in UTC, to the millisecond. After 30 days a `ready` one is erased.
    #[schema(value_type = String, format = DateTime)]
    created_at: Timestamp,
}

/// A page of the drafts that wait for the person, newest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Drafts {
    items: Vec<Draft>,
    /// What `after` takes to read the next page; `null` on the last.
    next: Option<String>,
}

impl From<draft::Draft> for Draft {
    fn from(draft: draft::Draft) -> Self {
        let state = draft.state().code();
        let (account, parts, possible_duplicate) = match draft.proposal {
            Some(proposal) => (
                proposal.account,
                proposal.parts,
                proposal.possible_duplicate,
            ),
            None => Default::default(),
        };
        let category: Option<CategoryChoice> = parts.kind.and_then(ReadKind::category);
        Self {
            id: draft.id.to_string(),
            source: draft.source.code(),
            state,
            account_id: account.map(|id| id.to_string()),
            kind: parts.kind.map(|kind| kind.kind().code()),
            amount: parts.amount.map(|amount| amount.amount().to_string()),
            currency: parts.currency.map(|code| code.as_str().to_owned()),
            category: category.map(TransactionCategory::of),
            occurred_at: parts.occurred_at.map(Timestamp::from),
            merchant: parts.merchant.map(|name| name.as_str().to_owned()),
            possible_duplicate: possible_duplicate.map(Transaction::from),
            created_at: draft.created_at.into(),
        }
    }
}

impl From<Page<draft::Draft>> for Drafts {
    fn from(page: Page<draft::Draft>) -> Self {
        let page = page.map(Draft::from);
        Self {
            items: page.items,
            next: page.next.map(|next| next.as_str().to_owned()),
        }
    }
}
