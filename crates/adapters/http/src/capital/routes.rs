//! The routes of accounts (BAR-22 spec §3.14, §3.15, §3.18; BAR-23 plan S8).

use std::sync::Arc;

use axum::extract::State;
use barras_capital::application::{
    ArchiveAccount, ArchiveAccountInput, CreateAccount, ListAccounts, UpdateAccount,
};
use barras_capital::domain::account::AccountId;
use barras_capital::domain::errors::CapitalError as E;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::dto::{Account, AccountUpdate, Accounts, NewAccount};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson};
use crate::router::{Access, ApiRouter};

/// The use cases the routes of accounts call, which the composition root builds.
pub struct CapitalUseCases {
    pub list_accounts: ListAccounts,
    pub create_account: CreateAccount,
    pub update_account: UpdateAccount,
    pub archive_account: ArchiveAccount,
}

type UseCases = State<Arc<CapitalUseCases>>;

/// The routes of accounts, over `use_cases`.
pub fn capital_routes(use_cases: CapitalUseCases) -> ApiRouter {
    let read = || Access::to(Permission::CapitalRead);
    let write = || Access::to(Permission::CapitalWrite);
    ApiRouter::new()
        .route(routes!(list_accounts), read(), &[E::UNAVAILABLE])
        .route(
            routes!(create_account),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::ACCOUNT_LIMIT_REACHED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(update_account),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::INSTITUTION_NOT_ALLOWED,
                E::ACCOUNT_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(archive_account),
            write(),
            &[E::ACCOUNT_NOT_FOUND, E::ACCOUNT_NOT_EMPTY, E::UNAVAILABLE],
        )
        .with_state(Arc::new(use_cases))
}

/// The signed-in person's accounts that are not archived.
#[utoipa::path(
    get,
    path = "/accounts",
    tag = "capital",
    responses(
        (status = 200, description = "The accounts, oldest first", body = SuccessEnvelope<Accounts>),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_accounts(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Accounts> {
    let accounts = use_cases.list_accounts.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Accounts read", accounts.into()))
}

/// Opens an account with the money it holds.
///
/// Every kind but cash names its institution, and cash names none. A person holds at most 50
/// accounts that are not archived.
#[utoipa::path(
    post,
    path = "/accounts",
    tag = "capital",
    request_body = NewAccount,
    responses(
        (status = 201, description = "The account opened", body = SuccessEnvelope<Account>),
        (
            status = 409,
            description = "`ACCOUNT_LIMIT_REACHED`: the person holds 50 accounts already",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, an institution for cash or none for another kind included",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn create_account(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewAccount>,
) -> ApiResult<Account> {
    let input = body.into_input(principal.user_id)?;
    let account = use_cases.create_account.execute(input).await?;
    Ok(ApiSuccess::created("Account opened", account.into()))
}

/// Changes an account's name, institution and balance.
///
/// Its kind and its currency never change.
#[utoipa::path(
    put,
    path = "/accounts/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The account's id")),
    request_body = AccountUpdate,
    responses(
        (status = 200, description = "The account as changed", body = SuccessEnvelope<Account>),
        (
            status = 404,
            description = "`ACCOUNT_NOT_FOUND`: the person has no account of that id that is not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule; `INSTITUTION_NOT_ALLOWED`: an institution for cash, or none for another kind",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn update_account(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<AccountUpdate>,
) -> ApiResult<Account> {
    let input = body.into_input(principal.user_id, AccountId::from_uuid(id))?;
    let account = use_cases.update_account.execute(input).await?;
    Ok(ApiSuccess::ok("Account changed", account.into()))
}

/// Archives an account that holds no money.
///
/// It leaves the list, and its id answers `ACCOUNT_NOT_FOUND` from then on.
#[utoipa::path(
    post,
    path = "/accounts/{id}/archive",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The account's id")),
    responses(
        (status = 200, description = "The account is archived", body = SuccessEnvelope<NoData>),
        (
            status = 404,
            description = "`ACCOUNT_NOT_FOUND`: the person has no account of that id that is not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`ACCOUNT_NOT_EMPTY`: its balance is not 0",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn archive_account(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    let input = ArchiveAccountInput {
        user: principal.user_id,
        id: AccountId::from_uuid(id),
    };
    use_cases.archive_account.execute(input).await?;
    Ok(ApiSuccess::ok("Account archived", NoData))
}
