//! The routes of what a person asked to repeat every month (BAR-43 spec §3.14, §3.17). `POST
//! /api/v1/transactions` starts one, and `barras-ingest` records them.

use axum::extract::State;
use barras_capital::application::{
    ChangeRepetition, ListRepetitions, StopRepetition, StopRepetitionInput,
};
use barras_capital::domain::errors::CapitalError as E;
use barras_capital::domain::repetition::RepetitionId;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::Shared;
use super::dto::{Repetition, RepetitionUpdate, Repetitions};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson};
use crate::router::{Access, ApiRouter};

/// The use cases of what a person asked to repeat every month.
pub struct RepetitionUseCases {
    pub list: ListRepetitions,
    pub change: ChangeRepetition,
    pub stop: StopRepetition,
}

/// The routes, over the use cases of capital, which hold these.
pub(super) fn repetition_routes() -> ApiRouter<Shared> {
    let write = || Access::to(Permission::CapitalWrite);
    ApiRouter::new()
        .route(
            routes!(list_repetitions),
            Access::to(Permission::CapitalRead),
            &[E::UNAVAILABLE],
        )
        .route(
            routes!(change_repetition),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::REPETITION_NOT_FOUND,
                E::ACCOUNT_NOT_FOUND,
                E::CATEGORY_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(stop_repetition),
            write(),
            &[E::REPETITION_NOT_FOUND, E::UNAVAILABLE],
        )
}

/// What the person asked to repeat every month, in the order they were started.
///
/// All of them, at most 50, those that an archived account stopped included. `POST
/// /api/v1/transactions` with `repeatsMonthly` starts one.
#[utoipa::path(
    get,
    path = "/repetitions",
    tag = "capital",
    responses(
        (status = 200, description = "The repetitions", body = SuccessEnvelope<Repetitions>),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_repetitions(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
) -> ApiResult<Repetitions> {
    let repetitions = use_cases
        .repetitions
        .list
        .execute(principal.user_id)
        .await?;
    Ok(ApiSuccess::ok("Repetitions read", repetitions.into()))
}

/// Changes a repetition: every part of it but its kind.
///
/// Nothing it recorded changes, and a month recorded stays the only one of its month. A new `day`
/// takes effect in the month that comes next, or in the one after when that day has gone by there. An
/// active account in place of an archived one makes it record again, from today on. It keeps a
/// category that was archived since, as long as the category does not change.
#[utoipa::path(
    put,
    path = "/repetitions/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The repetition's id")),
    request_body = RepetitionUpdate,
    responses(
        (
            status = 200,
            description = "The repetition as changed, with the day it records next",
            body = SuccessEnvelope<Repetition>,
        ),
        (
            status = 404,
            description = "`REPETITION_NOT_FOUND`: the person has no repetition of that id; \
                           `ACCOUNT_NOT_FOUND`: the person has no account of that id that is not \
                           archived; `CATEGORY_NOT_FOUND`: the code is of the other kind, or the \
                           person made no category of that id and of the repetition's kind that is \
                           not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn change_repetition(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<RepetitionUpdate>,
) -> ApiResult<Repetition> {
    let input = body.into_input(principal.user_id, RepetitionId::from_uuid(id))?;
    let changed = use_cases.repetitions.change.execute(input).await?;
    Ok(ApiSuccess::ok("Repetition changed", changed.into()))
}

/// Stops a repetition for good. The transactions it recorded stay.
///
/// To start again, record another transaction with `repeatsMonthly`.
#[utoipa::path(
    delete,
    path = "/repetitions/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The repetition's id")),
    responses(
        (status = 200, description = "Stopped", body = SuccessEnvelope<NoData>),
        (
            status = 404,
            description = "`REPETITION_NOT_FOUND`: the person has no repetition of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn stop_repetition(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    let input = StopRepetitionInput {
        user: principal.user_id,
        id: RepetitionId::from_uuid(id),
    };
    use_cases.repetitions.stop.execute(input).await?;
    Ok(ApiSuccess::ok("Repetition stopped", NoData))
}
