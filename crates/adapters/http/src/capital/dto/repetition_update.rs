//! `RepetitionUpdate`: the body of `PUT /api/v1/repetitions/{id}`, which sets every part of one but
//! its kind.

use barras_capital::application::ChangeRepetitionInput;
use barras_capital::domain::repetition::{RepetitionDay, RepetitionId};
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::transaction_details::TransactionCategory;
use super::{account as account_of, amount, note, required};
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// What a repetition is to be, whole. Its kind is not here, since it never changes.
// No `Debug`: it holds what a person earns or spends, and what they wrote about it.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RepetitionUpdate {
    /// The account the money is to come into or go out of, one that is not archived.
    // Each required field is read as an `Option`, for the reason `NewMovement` gives.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    account_id: Option<String>,
    /// How much, in the account's currency: above zero, as a decimal string with at most two
    /// places.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$"
    )]
    amount: Option<String>,
    /// A category of the repetition's kind.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    category: Option<TransactionCategory>,
    /// What the person writes about it, on one line: 1 to 200 characters once trimmed; `null` or
    /// left out for none.
    #[garde(skip)]
    note: Option<String>,
    /// The day of the month to record on. A month that lacks it takes its last one.
    #[garde(skip)]
    #[schema(required = true, nullable = false, minimum = 1, maximum = 31)]
    day: Option<u8>,
}

impl RepetitionUpdate {
    pub(crate) fn into_input(
        self,
        user: UserId,
        id: RepetitionId,
    ) -> Result<ChangeRepetitionInput, ApiError> {
        let mut refusals = Refusals::default();
        let account = self.account_id.as_deref();
        let account = required(&mut refusals, "accountId", account, account_of);
        let amount = required(&mut refusals, "amount", self.amount.as_deref(), amount);
        let category = refusals.require("category", self.category);
        // Its kind is the repetition's, which the use case knows, so either catalog does here.
        let category = category.and_then(|category| category.named(&mut refusals, None));
        let note = note(&mut refusals, self.note);
        let day = refusals.require("day", self.day);
        let day = day.and_then(|day| refusals.read("day", RepetitionDay::new(day), IS_NOT_VALID));
        let read = account.zip(amount).zip(category).zip(note).zip(day);
        let ((((account, amount), category), note), day) = refusals.finish(read)?;
        Ok(ChangeRepetitionInput {
            user,
            id,
            account,
            amount,
            category,
            note,
            day,
        })
    }
}
