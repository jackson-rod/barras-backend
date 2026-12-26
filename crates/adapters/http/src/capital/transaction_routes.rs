//! The routes of a person's income and expenses (BAR-43 spec §3.14).

use axum::extract::State;
use barras_capital::application::{
    DeleteTransaction, DeleteTransactionInput, EditTransaction, ListTransactions, RecordTransaction,
};
use barras_capital::domain::errors::CapitalError as E;
use barras_capital::domain::transaction::TransactionId;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::Shared;
use super::dto::{
    Account, NewTransaction, TransactionDetails, TransactionPage, TransactionRecorded, Transactions,
};
use super::made;
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson, ValidatedQuery};
use crate::router::{Access, ApiRouter};

/// The use cases of a person's income and expenses.
pub struct TransactionUseCases {
    pub list: ListTransactions,
    pub record: RecordTransaction,
    pub edit: EditTransaction,
    pub delete: DeleteTransaction,
}

/// The routes, over the use cases of capital, which hold these.
pub(super) fn transaction_routes() -> ApiRouter<Shared> {
    let write = || Access::to(Permission::CapitalWrite);
    ApiRouter::new()
        .route(
            routes!(list_transactions),
            Access::to(Permission::CapitalRead),
            &[
                ApiError::VALIDATION_FAILED,
                E::ACCOUNT_NOT_FOUND,
                E::CATEGORY_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(record_transaction),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::TRANSACTION_DATE_NOT_VALID,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::TRANSACTION_LIMIT_REACHED,
                E::REPETITION_LIMIT_REACHED,
                E::ACCOUNT_NOT_FOUND,
                E::CATEGORY_NOT_FOUND,
                E::BALANCE_OUT_OF_RANGE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(edit_transaction),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::TRANSACTION_DATE_NOT_VALID,
                E::TRANSACTION_NOT_FOUND,
                E::ACCOUNT_NOT_FOUND,
                E::CATEGORY_NOT_FOUND,
                E::BALANCE_OUT_OF_RANGE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(delete_transaction),
            write(),
            &[
                E::TRANSACTION_NOT_FOUND,
                E::ACCOUNT_NOT_FOUND,
                E::BALANCE_OUT_OF_RANGE,
                E::UNAVAILABLE,
            ],
        )
}

/// A page of the person's income and expenses, newest first.
///
/// Those of one instant come in the order of their ids, the highest first. The ones of an archived
/// account or category are there too. Each parameter keeps to what it names, and they add up.
#[utoipa::path(
    get,
    path = "/transactions",
    tag = "capital",
    params(
        (
            "month" = Option<String>,
            Query,
            pattern = "^[0-9]{4}-(0[1-9]|1[0-2])$",
            description = "A month of the person's time zone, such as `2026-12`",
        ),
        ("kind" = Option<String>, Query, description = "`income` or `expense`"),
        (
            "category" = Option<String>,
            Query,
            description = "A category: the code of one everyone has, or the id of one the person \
                           made. `other` is a code of both kinds, so `kind` tells them apart",
        ),
        (
            "account" = Option<String>,
            Query,
            format = "uuid",
            description = "The id of an account of the person's",
        ),
        (
            "limit" = Option<u32>,
            Query,
            minimum = 1,
            maximum = 50,
            description = "How many at most, 20 when left out",
        ),
        (
            "after" = Option<String>,
            Query,
            description = "The `next` of the page before, as it was given, with the same other \
                           parameters; the newest when left out",
        ),
    ),
    responses(
        (status = 200, description = "The page", body = SuccessEnvelope<Transactions>),
        (
            status = 404,
            description = "`ACCOUNT_NOT_FOUND`: the person never had the account; \
                           `CATEGORY_NOT_FOUND`: the person never made the category",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a parameter breaks its rule, `category` is a code \
                           `kind` does not have, or `after` is not the `next` of a page",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_transactions(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    ValidatedQuery(page): ValidatedQuery<TransactionPage>,
) -> ApiResult<Transactions> {
    let input = page.into_input(principal.user_id)?;
    let transactions = use_cases.transactions.list.execute(input).await?;
    Ok(ApiSuccess::ok("Transactions read", transactions.into()))
}

/// Records an income or an expense, and changes its account's balance by it.
///
/// The balance changes whatever the date, and an expense may take it below zero. A transaction
/// sent again under its `id` is recorded once: when no answer came, or a 503 did, send the same
/// body again. A person keeps at most 100,000 transactions.
///
/// With `repeatsMonthly` it also starts a repetition, of `GET /api/v1/repetitions`: both are made or
/// neither is, and a body sent again starts no second one.
#[utoipa::path(
    post,
    path = "/transactions",
    tag = "capital",
    request_body = NewTransaction,
    responses(
        (
            status = 200,
            description = "An earlier try had recorded it: the transaction and its account as they \
                           are now, and nothing changed",
            body = SuccessEnvelope<TransactionRecorded>,
        ),
        (
            status = 201,
            description = "The transaction recorded, and its account",
            body = SuccessEnvelope<TransactionRecorded>,
        ),
        (
            status = 404,
            description = "`ACCOUNT_NOT_FOUND`: the person has no account of that id that is not \
                           archived; `CATEGORY_NOT_FOUND`: the person made no category of that id \
                           and of the transaction's kind that is not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`BALANCE_OUT_OF_RANGE`: the account's balance would be larger than its \
                           figure can say; `TRANSACTION_LIMIT_REACHED`: the person keeps 100,000 \
                           transactions already, or deleted 100,000 records, of any kind, in the \
                           last 91 days; `REPETITION_LIMIT_REACHED`: the person has 50 \
                           repetitions already, so nothing was recorded; `RECORD_ID_TAKEN`: the \
                           `id` is of another record; `RECORD_DELETED`: the person deleted the transaction of that \
                           `id`",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, or a new \
                           `id` was made over 90 days ago or over a day ahead; \
                           `TRANSACTION_DATE_NOT_VALID`: the date is in the future or before 1900",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn record_transaction(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewTransaction>,
) -> ApiResult<TransactionRecorded> {
    let input = body.into_input(principal.user_id)?;
    let recorded = use_cases.transactions.record.execute(input).await;
    made::answer(recorded, "Transaction recorded")
}

/// Changes an income or an expense: every part of it, its kind and its account included.
///
/// It starts no repetition, nor changes the one that recorded it or that it started.
/// The balance of each account it touches changes with it. A transaction keeps a category that was
/// archived since, as long as neither the category nor the kind changes.
#[utoipa::path(
    put,
    path = "/transactions/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The transaction's id")),
    request_body = TransactionDetails,
    responses(
        (
            status = 200,
            description = "The transaction as changed, and each account it changed",
            body = SuccessEnvelope<TransactionRecorded>,
        ),
        (
            status = 404,
            description = "`TRANSACTION_NOT_FOUND`: the person has no transaction of that id; \
                           `ACCOUNT_NOT_FOUND`: the account it is in, or the one it would be in, \
                           is archived or none of the person's; `CATEGORY_NOT_FOUND`: the person \
                           made no category of that id and of the transaction's kind that is not \
                           archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`BALANCE_OUT_OF_RANGE`: an account's balance would be larger than its \
                           figure can say",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule; \
                           `TRANSACTION_DATE_NOT_VALID`: the date is in the future or before 1900",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn edit_transaction(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<TransactionDetails>,
) -> ApiResult<TransactionRecorded> {
    let input = body.into_edit(principal.user_id, TransactionId::from_uuid(id))?;
    let recorded = use_cases.transactions.edit.execute(input).await?;
    Ok(ApiSuccess::ok("Transaction changed", recorded.into()))
}

/// Deletes an income or an expense for good, and undoes what it did to its account's balance.
#[utoipa::path(
    delete,
    path = "/transactions/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The transaction's id")),
    responses(
        (
            status = 200,
            description = "The account without the transaction",
            body = SuccessEnvelope<Account>,
        ),
        (
            status = 404,
            description = "`TRANSACTION_NOT_FOUND`: the person has no transaction of that id; \
                           `ACCOUNT_NOT_FOUND`: its account is archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`BALANCE_OUT_OF_RANGE`: without it, the account's balance would be \
                           larger than its figure can say",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn delete_transaction(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<Account> {
    let input = DeleteTransactionInput {
        user: principal.user_id,
        id: TransactionId::from_uuid(id),
    };
    let account = use_cases.transactions.delete.execute(input).await?;
    Ok(ApiSuccess::ok("Transaction deleted", account.into()))
}
