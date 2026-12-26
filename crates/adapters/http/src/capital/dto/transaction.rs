//! `Transaction`, `Transactions` and `TransactionRecorded`: a person's income and expenses as their
//! routes answer them.

use barras_capital::domain::transaction;
use barras_capital::ports;
use barras_kernel::Page;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::Account;
use super::transaction_details::TransactionCategory;
use crate::timestamp::Timestamp;

/// An income or an expense.
// No `Debug`: it holds what a person earned or spent, and what they wrote about it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Transaction {
    /// The id by which the transaction is changed and deleted.
    #[schema(format = "uuid")]
    id: String,
    /// The account the money came into or went out of, which may be archived since: `GET
    /// /api/v1/accounts` no longer holds it, and the transaction can no longer change.
    #[schema(format = "uuid")]
    account_id: String,
    /// `income` or `expense`.
    kind: &'static str,
    /// How much, above zero, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: String,
    /// The currency of the amount, its account's.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// Its category, which may be archived since.
    category: TransactionCategory,
    /// When it happened, in UTC, to the millisecond.
    #[schema(value_type = String, format = DateTime)]
    occurred_at: Timestamp,
    /// What the person wrote about it; `null` when nothing.
    note: Option<String>,
    /// Whether a repetition recorded it, on its day, and not the person: `false` for the one that
    /// started the repetition too. It is changed and deleted as any other.
    repeated: bool,
}

/// A page of the person's income and expenses, newest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Transactions {
    items: Vec<Transaction>,
    /// What `after` takes to read the next page; `null` on the last.
    next: Option<String>,
}

/// The transaction, as the list now gives it, and each account the request changed.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TransactionRecorded {
    transaction: Transaction,
    /// The transaction's account, with its balance after it; then the one it left, when a change
    /// moved it to another.
    #[schema(min_items = 1, max_items = 2)]
    accounts: Vec<Account>,
}

impl From<transaction::Transaction> for Transaction {
    fn from(transaction: transaction::Transaction) -> Self {
        let details = transaction.details;
        Self {
            id: transaction.id.to_string(),
            account_id: details.account.to_string(),
            kind: details.kind().code(),
            amount: details.amount.amount().to_string(),
            currency: transaction.currency.as_str().to_owned(),
            category: TransactionCategory::of(details.category),
            occurred_at: details.occurred_at.into(),
            note: details.note.map(|note| note.as_str().to_owned()),
            repeated: transaction.is_repeated,
        }
    }
}

impl From<Page<transaction::Transaction>> for Transactions {
    fn from(page: Page<transaction::Transaction>) -> Self {
        let page = page.map(Transaction::from);
        Self {
            items: page.items,
            next: page.next.map(|next| next.as_str().to_owned()),
        }
    }
}

impl From<ports::TransactionRecorded> for TransactionRecorded {
    fn from(recorded: ports::TransactionRecorded) -> Self {
        let accounts = recorded.accounts;
        let accounts = std::iter::once(accounts.account).chain(accounts.left);
        Self {
            transaction: recorded.transaction.into(),
            accounts: accounts.map(Account::from).collect(),
        }
    }
}
