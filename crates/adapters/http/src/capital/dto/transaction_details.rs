//! `TransactionDetails`: the body of `POST /api/v1/transactions` and of `PUT
//! /api/v1/transactions/{id}`, which sets every part of one.

use barras_capital::application::{EditTransactionInput, RecordTransactionInput};
use barras_capital::domain::account::AccountId;
use barras_capital::domain::category::CategoryId;
use barras_capital::domain::category_choice::{CategoryChoice, CategoryFilter, DefaultCategory};
use barras_capital::domain::note::Note;
use barras_capital::domain::transaction::{self, TransactionId};
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_kernel::UserId;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{amount, instant, required};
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

impl TransactionCategory {
    pub(super) fn of(category: CategoryChoice) -> Self {
        let (code, id) = match category {
            CategoryChoice::Default(category) => (Some(category.code().to_owned()), None),
            CategoryChoice::Own { id, .. } => (None, Some(id.to_string())),
        };
        Self { code, id }
    }

    /// The category of a transaction of `kind`. Without a kind, a code is judged by both catalogs.
    fn choice(
        &self,
        refusals: &mut Refusals,
        kind: Option<TransactionKind>,
    ) -> Option<CategoryChoice> {
        match (self.code.as_deref(), self.id.as_deref(), kind) {
            (Some(code), None, Some(kind)) => {
                let category = DefaultCategory::read(kind, code);
                let category = refusals.read("category.code", category, IS_NOT_ACCEPTED);
                category.map(CategoryChoice::Default)
            }
            (Some(code), None, None) => {
                let known = CategoryFilter::code(None, code);
                refusals.read("category.code", known, IS_NOT_ACCEPTED);
                None
            }
            (None, Some(id), kind) => {
                let id = refusals.read("category.id", CategoryId::parse(id), IS_NOT_VALID)?;
                kind.map(|kind| CategoryChoice::Own { id, kind })
            }
            (Some(_), Some(_), _) | (None, None, _) => {
                refusals.refuse("category", IS_NOT_VALID);
                None
            }
        }
    }
}

impl TransactionDetails {
    fn read(self) -> Result<transaction::TransactionDetails, ApiError> {
        let mut refusals = Refusals::default();
        let account = self.account_id.as_deref();
        let account = required(&mut refusals, "accountId", account, |refusals, key, id| {
            refusals.read(key, AccountId::parse(id), IS_NOT_VALID)
        });
        let kind = self.kind.as_deref();
        let kind = required(&mut refusals, "kind", kind, Refusals::code);
        let amount = required(&mut refusals, "amount", self.amount.as_deref(), amount);
        let category = refusals.require("category", self.category);
        let category = category.and_then(|category| category.choice(&mut refusals, kind));
        let occurred_at = self.occurred_at.as_deref();
        let occurred_at = required(&mut refusals, "occurredAt", occurred_at, instant);
        let note = refusals.optional(self.note, |refusals, note| {
            refusals.read("note", Note::parse(note), IS_NOT_VALID)
        });
        let details = account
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
            });
        refusals.finish(details)
    }

    pub(crate) fn into_record(self, user: UserId) -> Result<RecordTransactionInput, ApiError> {
        let details = self.read()?;
        Ok(RecordTransactionInput { user, details })
    }

    pub(crate) fn into_edit(
        self,
        user: UserId,
        id: TransactionId,
    ) -> Result<EditTransactionInput, ApiError> {
        let details = self.read()?;
        Ok(EditTransactionInput { user, id, details })
    }
}
