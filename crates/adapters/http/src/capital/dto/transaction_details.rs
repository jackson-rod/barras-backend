//! `TransactionDetails`: the body of `PUT /api/v1/transactions/{id}`, which sets every part of one;
//! `DraftConfirmation`: that of `POST /api/v1/drafts/{id}/confirm`, the same under the id the app
//! gives; and `NewTransaction`: that of `POST /api/v1/transactions`, which alone may start a
//! repetition (BAR-43 spec §3.17), so the other two refuse its field as any unknown one.

use barras_capital::application::{
    ConfirmDraftInput, EditTransactionInput, RecordTransactionInput,
};
use barras_capital::domain::category::CategoryId;
use barras_capital::domain::category_choice::{CategoryChoice, CategoryFilter};
use barras_capital::domain::draft::DraftId;
use barras_capital::domain::transaction::{self, TransactionId};
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_kernel::UserId;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{account, amount, instant, note, record_id, required};
use crate::error::ApiError;
use crate::extract::{IS_NOT_ACCEPTED, IS_NOT_VALID};
use crate::refusals::Refusals;

/// The category of an income or an expense, by its `code` or by its `id`: one of the two, and the
/// other `null` or left out.
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TransactionCategory {
    /// A category everyone has: a code of `defaults` in `GET /api/v1/categories`, of the
    /// transaction's kind.
    code: Option<String>,
    /// A category the person made, of the transaction's kind.
    #[schema(format = "uuid")]
    id: Option<String>,
}

/// What an income or an expense is, whole.
// No `Debug`: it holds what a person earned or spent, and what they wrote about it.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TransactionDetails {
    /// The account the money came into or went out of.
    // Each required field is read as an `Option`, for the reason `NewMovement` gives.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    account_id: Option<String>,
    /// `income` or `expense`.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    kind: Option<String>,
    /// How much, in the account's currency: above zero, as a decimal string with at most two
    /// places.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$"
    )]
    amount: Option<String>,
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    category: Option<TransactionCategory>,
    /// When it happened, in RFC 3339 with its offset, from 1900 to now.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = DateTime)]
    occurred_at: Option<String>,
    /// What the person writes about it, on one line: 1 to 200 characters once trimmed; `null` or
    /// left out for none.
    #[garde(skip)]
    note: Option<String>,
}

/// An income or an expense to record, whole, under the id the app gave it.
// The fields of `TransactionDetails` again: serde refuses an unknown field of a flattened struct by
// no rule. No `Debug`, for the reason `TransactionDetails` gives.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewTransaction {
    /// The transaction's id, a UUID version 7 the app makes once and sends on every try.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    id: Option<String>,
    /// The account the money came into or went out of.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    account_id: Option<String>,
    /// `income` or `expense`.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    kind: Option<String>,
    /// How much, in the account's currency: above zero, as a decimal string with at most two
    /// places.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$"
    )]
    amount: Option<String>,
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    category: Option<TransactionCategory>,
    /// When it happened, in RFC 3339 with its offset, from 1900 to now.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = DateTime)]
    occurred_at: Option<String>,
    /// What the person writes about it, on one line: 1 to 200 characters once trimmed; `null` or
    /// left out for none.
    #[garde(skip)]
    note: Option<String>,
    /// Whether it also starts a repetition, which records the same again on its day of each month
    /// from the next one on: the day of `occurredAt` in the person's time zone, or the last of a
    /// month that lacks it. `false`, `null` or left out for none.
    #[garde(skip)]
    repeats_monthly: Option<bool>,
}

/// The income or the expense a draft became, whole, under the id the app gave it.
// The fields of `TransactionDetails` again, for the reason `NewTransaction` gives, and no `Debug`.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DraftConfirmation {
    /// The transaction's id, a UUID version 7 the app makes once and sends on every try.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    id: Option<String>,
    /// The account the money came into or went out of.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    account_id: Option<String>,
    /// `income` or `expense`.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    kind: Option<String>,
    /// How much, in the account's currency: above zero, as a decimal string with at most two
    /// places.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$"
    )]
    amount: Option<String>,
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    category: Option<TransactionCategory>,
    /// When it happened, in RFC 3339 with its offset, from 1900 to now.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = DateTime)]
    occurred_at: Option<String>,
    /// What the person writes about it, on one line: 1 to 200 characters once trimmed; `null` or
    /// left out for none.
    #[garde(skip)]
    note: Option<String>,
}

impl TransactionCategory {
    pub(super) fn of(category: CategoryChoice) -> Self {
        let (code, id) = match category {
            CategoryChoice::Default(category) => (Some(category.code().to_owned()), None),
            CategoryChoice::Own { id, .. } => (None, Some(id.to_string())),
        };
        Self { code, id }
    }

    /// The category it names, a code judged by the catalog of `kind`, or by both without one.
    pub(super) fn named(
        &self,
        refusals: &mut Refusals,
        kind: Option<TransactionKind>,
    ) -> Option<CategoryFilter> {
        match (self.code.as_deref(), self.id.as_deref()) {
            (Some(code), None) => {
                let named = CategoryFilter::code(kind, code);
                refusals.read("category.code", named, IS_NOT_ACCEPTED)
            }
            (None, Some(id)) => {
                let id = refusals.read("category.id", CategoryId::parse(id), IS_NOT_VALID);
                id.map(CategoryFilter::Own)
            }
            (Some(_), Some(_)) | (None, None) => {
                refusals.refuse("category", IS_NOT_VALID);
                None
            }
        }
    }

    /// The category of a transaction of `kind`, or none without a kind.
    fn choice(
        &self,
        refusals: &mut Refusals,
        kind: Option<TransactionKind>,
    ) -> Option<CategoryChoice> {
        self.named(refusals, kind)?.of_kind(kind?)
    }
}

impl TransactionDetails {
    fn read(self, refusals: &mut Refusals) -> Option<transaction::TransactionDetails> {
        let account = required(refusals, "accountId", self.account_id.as_deref(), account);
        let kind = self.kind.as_deref();
        let kind = required(refusals, "kind", kind, Refusals::code);
        let amount = required(refusals, "amount", self.amount.as_deref(), amount);
        let category = refusals.require("category", self.category);
        let category = category.and_then(|category| category.choice(refusals, kind));
        let occurred_at = self.occurred_at.as_deref();
        let occurred_at = required(refusals, "occurredAt", occurred_at, instant);
        let note = note(refusals, self.note);
        account
            .zip(amount)
            .zip(category)
            .zip(occurred_at)
            .zip(note)
            .map(|((((account, amount), category), occurred_at), note)| {
                transaction::TransactionDetails {
                    account,
                    amount,
                    category,
                    occurred_at,
                    note,
                }
            })
    }

    pub(crate) fn into_edit(
        self,
        user: UserId,
        id: TransactionId,
    ) -> Result<EditTransactionInput, ApiError> {
        let mut refusals = Refusals::default();
        let details = self.read(&mut refusals);
        let details = refusals.finish(details)?;
        Ok(EditTransactionInput { user, id, details })
    }
}

/// The id and the details of a transaction to record, every field that breaks its rule named at once.
fn read_new(
    id: Option<&str>,
    details: TransactionDetails,
) -> Result<(TransactionId, transaction::TransactionDetails), ApiError> {
    let mut refusals = Refusals::default();
    let id = required(&mut refusals, "id", id, record_id);
    let details = details.read(&mut refusals);
    let (id, details) = refusals.finish(id.zip(details))?;
    Ok((TransactionId::from_uuid(id.as_uuid()), details))
}

impl NewTransaction {
    pub(crate) fn into_input(self, user: UserId) -> Result<RecordTransactionInput, ApiError> {
        let details = TransactionDetails {
            account_id: self.account_id,
            kind: self.kind,
            amount: self.amount,
            category: self.category,
            occurred_at: self.occurred_at,
            note: self.note,
        };
        let (id, details) = read_new(self.id.as_deref(), details)?;
        Ok(RecordTransactionInput {
            user,
            id,
            details,
            repeats_monthly: self.repeats_monthly.unwrap_or(false),
        })
    }
}

impl DraftConfirmation {
    pub(crate) fn into_input(
        self,
        user: UserId,
        draft: DraftId,
    ) -> Result<ConfirmDraftInput, ApiError> {
        let details = TransactionDetails {
            account_id: self.account_id,
            kind: self.kind,
            amount: self.amount,
            category: self.category,
            occurred_at: self.occurred_at,
            note: self.note,
        };
        let (id, details) = read_new(self.id.as_deref(), details)?;
        Ok(ConfirmDraftInput {
            user,
            draft,
            id,
            details,
        })
    }
}
