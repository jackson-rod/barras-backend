//! The routes of what Barras read and a person has not confirmed (BAR-43 spec §3.9, §3.14).

use axum::extract::State;
use barras_capital::application::{
    ConfirmDraft, ConfirmDraftInput, DiscardDraft, DiscardDraftInput, GetDraft, GetDraftInput,
    ListDrafts, ReadReceipt,
};
use barras_capital::domain::draft::DraftId;
use barras_capital::domain::errors::CapitalError as E;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::Shared;
use super::dto::{Draft, DraftPage, Drafts, NewReceipt, NewTransaction, TransactionRecorded};
use super::made;
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson, ValidatedQuery};
use crate::router::{Access, ApiRouter};

/// The use cases of a person's drafts.
pub struct DraftUseCases {
    pub read_receipt: ReadReceipt,
    pub list: ListDrafts,
    pub get: GetDraft,
    pub confirm: ConfirmDraft,
    pub discard: DiscardDraft,
}

/// The routes, over the use cases of capital, which hold these.
pub(super) fn draft_routes() -> ApiRouter<Shared> {
    let read = || Access::to(Permission::CapitalRead);
    let write = || Access::to(Permission::CapitalWrite);
    ApiRouter::new()
        .route(
            routes!(read_receipt),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::ACCOUNT_NOT_FOUND,
                E::RECEIPT_ALREADY_RECORDED,
                E::DRAFT_LIMIT_REACHED,
                E::RATE_LIMITED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(list_drafts),
            read(),
            &[ApiError::VALIDATION_FAILED, E::UNAVAILABLE],
        )
        .route(
            routes!(get_draft),
            read(),
            &[E::DRAFT_NOT_FOUND, E::UNAVAILABLE],
        )
        .route(
            routes!(confirm_draft),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::TRANSACTION_DATE_NOT_VALID,
                E::DRAFT_NOT_FOUND,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::TRANSACTION_LIMIT_REACHED,
                E::ACCOUNT_NOT_FOUND,
                E::CATEGORY_NOT_FOUND,
                E::BALANCE_OUT_OF_RANGE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(discard_draft),
            write(),
            &[E::DRAFT_NOT_FOUND, E::UNAVAILABLE],
        )
}

/// Reads a receipt from the text the phone found on its photo, and answers its draft.
///
/// The photo never leaves the phone, and the text is never stored. Whatever could not be told is
/// `null`, and a receipt with neither a total nor a date is `unreadable`. The same text sent again is
/// the same receipt: when no answer came, or a 503 did, send the same body again.
#[utoipa::path(
    post,
    path = "/receipts",
    tag = "capital",
    request_body = NewReceipt,
    responses(
        (
            status = 200,
            description = "The receipt was read before and its draft is `ready` still: the draft as \
                           it was, the account it was read with included",
            body = SuccessEnvelope<Draft>,
        ),
        (
            status = 201,
            description = "The draft of what was read now, `ready` or `unreadable`. A receipt that \
                           was unreadable, or whose draft was discarded or erased or whose \
                           transaction was deleted, is read again under the same id",
            body = SuccessEnvelope<Draft>,
        ),
        (
            status = 404,
            description = "`ACCOUNT_NOT_FOUND`: the person has no account of that id that is not \
                           archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`RECEIPT_ALREADY_RECORDED`: the receipt was confirmed, and its \
                           transaction is still there; `DRAFT_LIMIT_REACHED`: the person has 100 \
                           drafts to confirm already, or has had 100,000 in all",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule",
            body = ErrorEnvelope,
        ),
        (
            status = 429,
            description = "`RATE_LIMITED`: the person sent 60 receipts in the hour; `Retry-After` \
                           says when to try again",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn read_receipt(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewReceipt>,
) -> ApiResult<Draft> {
    let input = body.into_input(principal.user_id)?;
    let made = use_cases.drafts.read_receipt.execute(input).await;
    made::answer(made, "Receipt read")
}

/// A page of the drafts that wait for the person to confirm or discard them, newest first.
///
/// Only the `ready` ones. A draft waits 30 days, and then it is erased.
#[utoipa::path(
    get,
    path = "/drafts",
    tag = "capital",
    params(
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
            description = "The `next` of the page before, as it was given; the newest when left out",
        ),
    ),
    responses(
        (status = 200, description = "The page", body = SuccessEnvelope<Drafts>),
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
async fn list_drafts(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    ValidatedQuery(page): ValidatedQuery<DraftPage>,
) -> ApiResult<Drafts> {
    let input = page.into_input(principal.user_id)?;
    let drafts = use_cases.drafts.list.execute(input).await?;
    Ok(ApiSuccess::ok("Drafts read", drafts.into()))
}

/// A draft that waits for the person, an `unreadable` one included.
#[utoipa::path(
    get,
    path = "/drafts/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The draft's id")),
    responses(
        (status = 200, description = "The draft", body = SuccessEnvelope<Draft>),
        (
            status = 404,
            description = "`DRAFT_NOT_FOUND`: the person has no draft of that id, or it was \
                           confirmed, discarded or erased",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_draft(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<Draft> {
    let input = GetDraftInput {
        user: principal.user_id,
        id: DraftId::from_uuid(id),
    };
    let draft = use_cases.drafts.get.execute(input).await?;
    Ok(ApiSuccess::ok("Draft read", draft.into()))
}

/// Records the transaction a draft became, and closes the draft.
///
/// The body is the whole transaction as the person left it, by the rules of `POST
/// /api/v1/transactions`: nothing is taken from the draft. Sent again under its `id`, it is
/// recorded once: when no answer came, or a 503 did, send the same body again. Whatever is refused
/// leaves the draft as it was.
#[utoipa::path(
    post,
    path = "/drafts/{id}/confirm",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The draft's id")),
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
            description = "`DRAFT_NOT_FOUND`: the person has no draft of that id, or it was \
                           discarded, erased, or confirmed under another `id`; \
                           `ACCOUNT_NOT_FOUND`: the person has no account of that id that is not \
                           archived; `CATEGORY_NOT_FOUND`: the person made no category of that id \
                           and of the transaction's kind that is not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`BALANCE_OUT_OF_RANGE`: the account's balance would be larger than its \
                           figure can say; `TRANSACTION_LIMIT_REACHED`: the person keeps 100,000 \
                           transactions already, or deleted 100,000 records, of any kind, in the \
                           last 91 days; `RECORD_ID_TAKEN`: the `id` is of another record, or \
                           confirmed another draft; `RECORD_DELETED`: the person deleted the \
                           transaction of that `id`",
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
async fn confirm_draft(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<NewTransaction>,
) -> ApiResult<TransactionRecorded> {
    let transaction = body.into_input(principal.user_id)?;
    let input = ConfirmDraftInput {
        user: transaction.user,
        draft: DraftId::from_uuid(id),
        id: transaction.id,
        details: transaction.details,
    };
    let recorded = use_cases.drafts.confirm.execute(input).await;
    made::answer(recorded, "Transaction recorded")
}

/// Discards a draft, and erases what was read. No transaction is recorded.
#[utoipa::path(
    delete,
    path = "/drafts/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The draft's id")),
    responses(
        (status = 200, description = "Discarded", body = SuccessEnvelope<NoData>),
        (
            status = 404,
            description = "`DRAFT_NOT_FOUND`: the person has no draft of that id, or it was \
                           confirmed, discarded or erased",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn discard_draft(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    let input = DiscardDraftInput {
        user: principal.user_id,
        id: DraftId::from_uuid(id),
    };
    use_cases.drafts.discard.execute(input).await?;
    Ok(ApiSuccess::ok("Draft discarded", NoData))
}
