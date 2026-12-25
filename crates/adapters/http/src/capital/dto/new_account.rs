//! `NewAccount`: the body of `POST /api/v1/accounts`.

use barras_capital::application::CreateAccountInput;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::account_kind::AccountKind;
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{balance, institution, name, record_id};
use crate::error::ApiError;
use crate::extract::{IS_NOT_VALID, IS_REQUIRED};
use crate::refusals::Refusals;

/// A new account: its name, where its money is kept, its currency and the money it holds.
// No `Debug`: it holds the name a person wrote.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewAccount {
    /// The account's id, a UUID version 7 the app makes once and sends on every try.
    #[garde(skip)]
    #[schema(format = "uuid")]
    id: String,
    /// 1 to 64 characters, counted once the white space at both ends is trimmed.
    #[garde(skip)]
    #[schema(min_length = 1, max_length = 64)]
    name: String,
    /// Where its money is kept: `bank`, `exchange`, `broker`, `cash` or `credit_card`.
    #[garde(skip)]
    kind: String,
    /// A code of `institutions` in `GET /api/v1/options`: required for every kind but cash,
    /// and `null` or left out for cash.
    #[garde(skip)]
    institution: Option<String>,
    /// A code of `currencies` in `GET /api/v1/options`.
    #[garde(skip)]
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// What it holds, as a decimal string with at most two places: 0 or more, or below 0 for what
    /// is owed on a `credit_card`.
    #[garde(skip)]
    #[schema(pattern = r"^-?[0-9]{1,18}(\.[0-9]{1,2})?$")]
    balance: String,
}

impl NewAccount {
    pub(crate) fn into_input(self, user: UserId) -> Result<CreateAccountInput, ApiError> {
        let mut refusals = Refusals::default();
        let id = record_id(&mut refusals, "id", &self.id);
        let name = name(&mut refusals, &self.name);
        let kind = refusals.code::<AccountKind>("kind", &self.kind);
        let institution = institution(&mut refusals, self.institution);
        let currency = refusals.currency("currency", &self.currency);
        let balance = balance(&mut refusals, &self.balance);
        // The institution and the balance are judged against the kind here, where each is known
        // valid, so that the field to blame is named (BAR-23 plan R1); an update keeps its stored kind, which
        // the module judges.
        if let (Some(kind), Some(institution)) = (kind, institution)
            && !kind.fits(institution)
        {
            let message = match institution {
                None => IS_REQUIRED,
                Some(_) => IS_NOT_VALID,
            };
            refusals.refuse("institution", message);
        }
        if let (Some(kind), Some(balance)) = (kind, balance)
            && !kind.takes(balance)
        {
            refusals.refuse("balance", IS_NOT_VALID);
        }
        let (((((id, name), kind), institution), currency), balance) = refusals.finish(
            id.zip(name)
                .zip(kind)
                .zip(institution)
                .zip(currency)
                .zip(balance),
        )?;
        Ok(CreateAccountInput {
            user,
            id: AccountId::from_uuid(id.as_uuid()),
            name,
            kind,
            institution,
            currency,
            balance,
        })
    }
}
