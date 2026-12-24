//! `Account` and `Accounts`: an account as the routes of accounts answer it.

use barras_capital::domain::account;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

/// One of the signed-in person's accounts.
// No `Debug`: it holds the name a person wrote.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Account {
    /// The id by which the account is changed and archived.
    #[schema(format = "uuid")]
    id: String,
    /// The name the person gave it.
    name: String,
    /// Where its money is kept: `bank`, `exchange`, `broker`, `cash` or `credit_card`. It never changes.
    kind: String,
    /// A code of `institutions` in `GET /api/v1/options`; `null` for cash, which no institution
    /// holds.
    institution: Option<String>,
    /// The currency of its balance. It never changes.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// The money it holds, as a decimal string with two places; below zero when it owes
    /// money, as a credit card does.
    #[schema(pattern = r"^-?[0-9]{1,18}\.[0-9]{2}$")]
    balance: String,
}

/// The signed-in person's accounts that are not archived, oldest first.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Accounts {
    accounts: Vec<Account>,
}

impl From<account::Account> for Account {
    fn from(account: account::Account) -> Self {
        Self {
            id: account.id.to_string(),
            name: account.name.as_str().to_owned(),
            kind: account.kind.code().to_owned(),
            institution: account
                .institution
                .map(|institution| institution.code().to_owned()),
            currency: account.currency.as_str().to_owned(),
            balance: account.balance.amount().to_string(),
        }
    }
}

impl From<Vec<account::Account>> for Accounts {
    fn from(accounts: Vec<account::Account>) -> Self {
        Self {
            accounts: accounts.into_iter().map(Account::from).collect(),
        }
    }
}
