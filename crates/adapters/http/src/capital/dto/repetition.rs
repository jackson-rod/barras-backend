//! `Repetition` and `Repetitions`: what a person asked to repeat every month, as its routes answer
//! it.

use barras_capital::domain::repetition::{self, RepetitionState};
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::transaction_details::TransactionCategory;

/// An income or an expense that Barras records on its day of every month.
// No `Debug`: it holds what a person earns or spends, and what they wrote about it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Repetition {
    /// The id by which the repetition is changed and stopped.
    #[schema(format = "uuid")]
    id: String,
    /// The account the money comes into or goes out of, which `GET /api/v1/accounts` no longer
    /// holds when `state` is `account_archived`.
    #[schema(format = "uuid")]
    account_id: String,
    /// `income` or `expense`. It never changes.
    kind: &'static str,
    /// How much, above zero, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: String,
    /// The currency of the amount, its account's.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// Its category, which may be archived since: it goes on recording under it.
    category: TransactionCategory,
    /// What the person wrote about it, which each transaction takes; `null` when nothing.
    note: Option<String>,
    /// The day of the month it records on, as the person chose it. A month that lacks it takes its
    /// last one.
    #[schema(minimum = 1, maximum = 31)]
    day: u8,
    /// The day it records next, in the person's time zone, such as `2027-01-31`; one that has gone
    /// by is recorded soon, on that date, but stays so while the person is at the limit of
    /// transactions or the account cannot hold the result. `null` while `state` is
    /// `account_archived`, since it records nothing.
    #[schema(format = Date)]
    next_on: Option<String>,
    /// `active`, or `account_archived` when its account was archived: it then records nothing until
    /// the person gives it another account.
    state: &'static str,
}

/// Every repetition of the person, in the order they were started.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Repetitions {
    #[schema(max_items = 50)]
    repetitions: Vec<Repetition>,
}

impl From<repetition::Repetition> for Repetition {
    fn from(repetition: repetition::Repetition) -> Self {
        let details = repetition.details;
        // The day stored for one that is stopped is where it stood, and no day it will record.
        let next_on = match repetition.state {
            RepetitionState::Active => Some(repetition.next_on.to_string()),
            RepetitionState::AccountArchived => None,
        };
        Self {
            id: repetition.id.to_string(),
            account_id: details.account.to_string(),
            kind: details.category.kind().code(),
            amount: details.amount.amount().to_string(),
            currency: repetition.currency.as_str().to_owned(),
            category: TransactionCategory::of(details.category),
            note: details.note.map(|note| note.as_str().to_owned()),
            day: details.day.get(),
            next_on,
            state: repetition.state.code(),
        }
    }
}

impl From<Vec<repetition::Repetition>> for Repetitions {
    fn from(repetitions: Vec<repetition::Repetition>) -> Self {
        Self {
            repetitions: repetitions.into_iter().map(Repetition::from).collect(),
        }
    }
}
