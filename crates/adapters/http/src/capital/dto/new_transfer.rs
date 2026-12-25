//! `NewTransfer`: the body of `POST /api/v1/transfers`.

use barras_capital::application::RecordTransferInput;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::note::Note;
use barras_capital::domain::transfer::{self, TransferAccounts, TransferId};
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{amount, instant, record_id, required};
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Money to move from one account of the person's to another.
// No `Debug`: it holds what a person moves, and what they wrote about it.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewTransfer {
    /// The transfer's id, a UUID version 7 the app makes once and sends on every try.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    id: Option<String>,
    /// The account the money leaves.
    // Each required field is read as an `Option`, for the reason `NewMovement` gives.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    from_account_id: Option<String>,
    /// The account the money reaches, another than the first.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    to_account_id: Option<String>,
    /// How much leaves, in the currency of its account: above zero, as a decimal string with at
    /// most two places.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$"
    )]
    sent: Option<String>,
    /// How much arrives, in the currency of the account it reaches, written as `sent` is: when the
    /// two accounts are in different currencies, and only then. `null` or left out within one,
    /// where what arrives is what left.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$")]
    received: Option<String>,
    /// When it happened, in RFC 3339 with its offset, from 1900 to now.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = DateTime)]
    occurred_at: Option<String>,
    /// What the person writes about it, on one line: 1 to 200 characters once trimmed; `null` or
    /// left out for none.
    #[garde(skip)]
    note: Option<String>,
}

fn account(refusals: &mut Refusals, key: &str, id: &str) -> Option<AccountId> {
    refusals.read(key, AccountId::parse(id), IS_NOT_VALID)
}

impl NewTransfer {
    pub(crate) fn into_input(self, user: UserId) -> Result<RecordTransferInput, ApiError> {
        let mut refusals = Refusals::default();
        let id = required(&mut refusals, "id", self.id.as_deref(), record_id);
        let from = self.from_account_id.as_deref();
        let from = required(&mut refusals, "fromAccountId", from, account);
        let to = self.to_account_id.as_deref();
        let to = required(&mut refusals, "toAccountId", to, account);
        let accounts = from.zip(to).and_then(|(from, to)| {
            let accounts = TransferAccounts::new(from, to);
            refusals.read("toAccountId", accounts, IS_NOT_VALID)
        });
        let sent = required(&mut refusals, "sent", self.sent.as_deref(), amount);
        let received = refusals.optional(self.received, |refusals, received| {
            amount(refusals, "received", received)
        });
        let occurred_at = self.occurred_at.as_deref();
        let occurred_at = required(&mut refusals, "occurredAt", occurred_at, instant);
        let note = refusals.optional(self.note, |refusals, note| {
            refusals.read("note", Note::parse(note), IS_NOT_VALID)
        });
        let input = id
            .zip(accounts)
            .zip(sent)
            .zip(received)
            .zip(occurred_at)
            .zip(note)
            .map(
                |(((((id, accounts), sent), received), occurred_at), note)| RecordTransferInput {
                    user,
                    id: TransferId::from_uuid(id.as_uuid()),
                    transfer: transfer::NewTransfer {
                        accounts,
                        sent,
                        received,
                        occurred_at,
                        note,
                    },
                },
            );
        refusals.finish(input)
    }
}
