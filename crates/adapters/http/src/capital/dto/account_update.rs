//! `AccountUpdate`: the body of `PUT /api/v1/accounts/{id}`.

use barras_capital::application::UpdateAccountInput;
use barras_capital::domain::account::AccountId;
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{balance, institution, name};
use crate::error::ApiError;
use crate::refusals::Refusals;

/// An account's new name, institution and balance. Its kind and its currency never change.
// No `Debug`: it holds the name a person wrote.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AccountUpdate {
    /// 1 to 64 characters, counted once the white space at both ends is trimmed.
    #[garde(skip)]
    #[schema(min_length = 1, max_length = 64)]
    name: String,
    /// A code of `institutions` in `GET /api/v1/options`: required for every kind but cash,
    /// and `null` or left out for cash.
    #[garde(skip)]
    institution: Option<String>,
    /// What the person counts in it now, as a decimal string with at most two places: 0 or more,
    /// or below 0 for what is owed on a `credit_card`; below 0 on another kind answers
    /// `BALANCE_NOT_ALLOWED`.
    /// `null` or left out leaves the balance as it is, so that a change of the name never undoes
    /// what was recorded since the account was read.
    #[garde(skip)]
    #[schema(pattern = r"^-?[0-9]{1,18}(\.[0-9]{1,2})?$")]
    balance: Option<String>,
}

impl AccountUpdate {
    pub(crate) fn into_input(
        self,
        user: UserId,
        id: AccountId,
    ) -> Result<UpdateAccountInput, ApiError> {
        let mut refusals = Refusals::default();
        let name = name(&mut refusals, &self.name);
        let institution = institution(&mut refusals, self.institution);
        let balance = refusals.optional(self.balance, |refusals, amount| balance(refusals, amount));
        let ((name, institution), balance) = refusals.finish(name.zip(institution).zip(balance))?;
        Ok(UpdateAccountInput {
            user,
            id,
            name,
            institution,
            balance,
        })
    }
}
