//! The routes of the money a person moves between their accounts (ADR-0055; BAR-114 plan).

use axum::extract::State;
use barras_capital::application::{
    DeleteTransfer, DeleteTransferInput, ListTransfers, RecordTransfer,
};
use barras_capital::domain::errors::CapitalError as E;
use barras_capital::domain::transfer::TransferId;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::Shared;
use super::dto::{NewTransfer, TransferDeleted, TransferPage, TransferRecorded, Transfers};
use super::made;
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson, ValidatedQuery};
use crate::router::{Access, ApiRouter};

/// The use cases of a person's transfers.
pub struct TransferUseCases {
    pub list: ListTransfers,
    pub record: RecordTransfer,
    pub delete: DeleteTransfer,
}

/// The routes, over the use cases of capital, which hold these.
pub(super) fn transfer_routes() -> ApiRouter<Shared> {
    let write = || Access::to(Permission::CapitalWrite);
    ApiRouter::new()
        .route(
            routes!(list_transfers),
            Access::to(Permission::CapitalRead),
            &[
                ApiError::VALIDATION_FAILED,
                E::ACCOUNT_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(record_transfer),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::TRANSACTION_DATE_NOT_VALID,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::TRANSFER_LIMIT_REACHED,
                E::ACCOUNT_NOT_FOUND,
                E::CONVERTED_AMOUNT_NOT_VALID,
                E::BALANCE_OUT_OF_RANGE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(delete_transfer),
            write(),
            &[
                E::TRANSFER_NOT_FOUND,
                E::ACCOUNT_NOT_FOUND,
                E::BALANCE_OUT_OF_RANGE,
                E::UNAVAILABLE,
            ],
        )
}

/// A page of the money the person moved between their accounts, newest first.
///
/// Those of one instant come in the order of their ids, the highest first. The ones of an archived
/// account are there too.
#[utoipa::path(
    get,
    path = "/transfers",
    tag = "capital",
    params(
        (
            "account" = Option<String>,
            Query,
            format = "uuid",
            description = "The id of an account of the person's: the transfers that left it and \
                           those that reached it",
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
        (status = 200, description = "The page", body = SuccessEnvelope<Transfers>),
        (
            status = 404,
            description = "`ACCOUNT_NOT_FOUND`: the person never had the account",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a parameter breaks its rule, or `after` is not the \
                           `next` of a page",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_transfers(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    ValidatedQuery(page): ValidatedQuery<TransferPage>,
) -> ApiResult<Transfers> {
    let input = page.into_input(principal.user_id)?;
    let transfers = use_cases.transfers.list.execute(input).await?;
    Ok(ApiSuccess::ok("Transfers read", transfers.into()))
}

/// Moves money from one account to another, and changes both balances by it.
///
/// It is neither income nor expense, so no month counts it: paying a credit card is a transfer to
/// it. The balances change whatever the date, and that of the account the money leaves may go below
/// zero. A transfer is never edited: delete it and record another. One sent again under its
/// `id` is recorded once: when no answer came, or a 503 did, send the same body again. A person
/// keeps at most 100,000 transfers.
#[utoipa::path(
    post,
    path = "/transfers",
    tag = "capital",
    request_body = NewTransfer,
    responses(
        (
            status = 200,
            description = "An earlier try had recorded it: the transfer and both accounts \
                           as they are now, and nothing changed",
            body = SuccessEnvelope<TransferRecorded>,
        ),
        (
            status = 201,
            description = "The transfer recorded, and both accounts",
            body = SuccessEnvelope<TransferRecorded>,
        ),
        (
            status = 404,
            description = "`ACCOUNT_NOT_FOUND`: the person has no account of one of those ids that \
                           is not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`BALANCE_OUT_OF_RANGE`: the balance of one of the accounts would be \
                           larger than its figure can say; `TRANSFER_LIMIT_REACHED`: the person \
                           keeps 100,000 transfers already, or deleted 100,000 records, \
                           of any kind, in the last 91 days; `RECORD_ID_TAKEN`: the `id` is of \
                           another record; `RECORD_DELETED`: the person deleted the transfer of \
                           that `id`",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, both \
                           accounts are one, or a new `id` was made over 90 days ago or over a \
                           day ahead; `CONVERTED_AMOUNT_NOT_VALID`: the accounts are in \
                           different currencies and `received` is missing, or in one and it was \
                           sent; `TRANSACTION_DATE_NOT_VALID`: the date is in the future or before \
                           1900",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn record_transfer(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewTransfer>,
) -> ApiResult<TransferRecorded> {
    let input = body.into_input(principal.user_id)?;
    let done = use_cases.transfers.record.execute(input).await;
    made::answer(done, "Transfer recorded")
}

/// Deletes a transfer for good, and gives back to each account what it moved.
#[utoipa::path(
    delete,
    path = "/transfers/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The transfer's id")),
    responses(
        (
            status = 200,
            description = "The transfer is gone: both accounts without it",
            body = SuccessEnvelope<TransferDeleted>,
        ),
        (
            status = 404,
            description = "`TRANSFER_NOT_FOUND`: the person has no transfer of that id; \
                           `ACCOUNT_NOT_FOUND`: one of its accounts is archived, so it stays",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`BALANCE_OUT_OF_RANGE`: without it, the balance of one of the accounts \
                           would be larger than its figure can say",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn delete_transfer(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<TransferDeleted> {
    let input = DeleteTransferInput {
        user: principal.user_id,
        id: TransferId::from_uuid(id),
    };
    let sides = use_cases.transfers.delete.execute(input).await?;
    Ok(ApiSuccess::ok("Transfer deleted", sides.into()))
}
