//! The routes of capital: accounts, investments and their movements, categories, and Home (BAR-22
//! spec §3.11, §3.14, §3.15, §3.18; BAR-23 plan S8; BAR-24 plan S9, S11; BAR-26 plan S6; BAR-43
//! spec §3.14). Those of income and expenses are in `transaction_routes`, those of transfers in
//! `transfer_routes`, those of drafts in `draft_routes`, those of what repeats in
//! `repetition_routes`, and all join these here.

use std::sync::Arc;

use axum::extract::State;
use barras_capital::application::{
    ArchiveAccount, ArchiveAccountInput, ArchiveCategory, ArchiveCategoryInput, ArchiveInvestment,
    ArchiveInvestmentInput, CreateAccount, CreateCategory, CreateInvestment, DeleteMovement,
    DeleteMovementInput, GetDashboard, GetMonth, ListAccounts, ListCategories, ListInvestments,
    ListMovements, RecordMovement, RenameCategory, UpdateAccount, UpdateInvestment,
};
use barras_capital::domain::account::AccountId;
use barras_capital::domain::category::CategoryId;
use barras_capital::domain::errors::CapitalError as E;
use barras_capital::domain::investment::InvestmentId;
use barras_capital::domain::movement::MovementId;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::draft_routes::{DraftUseCases, draft_routes};
use super::dto::{
    Account, AccountUpdate, Accounts, Categories, Category, CategoryUpdate, Dashboard, Investment,
    InvestmentUpdate, Investments, MonthQuery, MonthSummary, MovementDeleted, MovementPage,
    MovementRecorded, Movements, NewAccount, NewCategory, NewInvestment, NewMovement,
};
use super::made;
use super::repetition_routes::{RepetitionUseCases, repetition_routes};
use super::transaction_routes::{TransactionUseCases, transaction_routes};
use super::transfer_routes::{TransferUseCases, transfer_routes};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson, ValidatedQuery};
use crate::router::{Access, ApiRouter};

/// The use cases the routes of capital call, which the composition root builds.
pub struct CapitalUseCases {
    pub list_accounts: ListAccounts,
    pub create_account: CreateAccount,
    pub update_account: UpdateAccount,
    pub archive_account: ArchiveAccount,
    pub list_investments: ListInvestments,
    pub create_investment: CreateInvestment,
    pub update_investment: UpdateInvestment,
    pub archive_investment: ArchiveInvestment,
    pub record_movement: RecordMovement,
    pub delete_movement: DeleteMovement,
    pub list_movements: ListMovements,
    pub list_categories: ListCategories,
    pub create_category: CreateCategory,
    pub rename_category: RenameCategory,
    pub archive_category: ArchiveCategory,
    pub transactions: TransactionUseCases,
    pub repetitions: RepetitionUseCases,
    pub transfers: TransferUseCases,
    pub drafts: DraftUseCases,
    pub get_month: GetMonth,
    pub get_dashboard: GetDashboard,
}

/// What the handlers of capital share.
pub(super) type Shared = Arc<CapitalUseCases>;

type UseCases = State<Shared>;

/// The routes of capital, over `use_cases`.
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
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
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
                E::BALANCE_NOT_ALLOWED,
                E::ACCOUNT_NOT_FOUND,
                E::BALANCE_OUT_OF_RANGE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(archive_account),
            write(),
            &[E::ACCOUNT_NOT_FOUND, E::ACCOUNT_NOT_EMPTY, E::UNAVAILABLE],
        )
        .route(routes!(list_investments), read(), &[E::UNAVAILABLE])
        .route(
            routes!(create_investment),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::INSTRUMENT_NOT_LINKABLE,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::INVESTMENT_LIMIT_REACHED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(update_investment),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::INSTRUMENT_NOT_LINKABLE,
                E::INVESTMENT_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(archive_investment),
            write(),
            &[
                E::INVESTMENT_NOT_FOUND,
                E::INVESTMENT_NOT_EMPTY,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(list_movements),
            read(),
            &[
                ApiError::VALIDATION_FAILED,
                E::INVESTMENT_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(record_movement),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::MOVEMENT_KIND_NOT_ALLOWED,
                E::MOVEMENT_DATE_NOT_VALID,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::INVESTMENT_NOT_FOUND,
                E::HOLDING_WOULD_BE_NEGATIVE,
                E::HOLDING_OUT_OF_RANGE,
                E::MOVEMENT_LIMIT_REACHED,
                E::ACCOUNT_NOT_FOUND,
                E::CONVERTED_AMOUNT_NOT_VALID,
                E::BALANCE_OUT_OF_RANGE,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(delete_movement),
            write(),
            &[
                E::INVESTMENT_NOT_FOUND,
                E::MOVEMENT_NOT_FOUND,
                E::HOLDING_WOULD_BE_NEGATIVE,
                E::HOLDING_OUT_OF_RANGE,
                E::BALANCE_OUT_OF_RANGE,
                E::UNAVAILABLE,
            ],
        )
        .route(routes!(list_categories), read(), &[E::UNAVAILABLE])
        .route(
            routes!(create_category),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::CATEGORY_LIMIT_REACHED,
                E::CATEGORY_NAME_TAKEN,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(rename_category),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::CATEGORY_NOT_FOUND,
                E::CATEGORY_NAME_TAKEN,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(archive_category),
            write(),
            &[E::CATEGORY_NOT_FOUND, E::UNAVAILABLE],
        )
        .merge(transaction_routes())
        .merge(repetition_routes())
        .merge(transfer_routes())
        .merge(draft_routes())
        .route(
            routes!(get_month),
            read(),
            &[
                ApiError::VALIDATION_FAILED,
                E::PLAN_REQUIRED,
                E::UNAVAILABLE,
            ],
        )
        .route(routes!(get_dashboard), read(), &[E::UNAVAILABLE])
        .with_state(Arc::new(use_cases))
}

/// What the signed-in person earned and spent in a month, and on which categories.
///
/// The month is one of their time zone. The current one, the one before and those to come are
/// everyone's; an older one needs a plan with `FULL_HISTORY`. A month with nothing in it gets every
/// figure at `0.00`. The transactions of archived accounts count.
#[utoipa::path(
    get,
    path = "/months",
    tag = "capital",
    params(
        (
            "month" = String,
            Query,
            pattern = "^[0-9]{4}-(0[1-9]|1[0-2])$",
            description = "The month, such as `2026-12`",
        ),
    ),
    responses(
        (
            status = 200,
            description = "The month's income, expenses and what is left, in every currency with a rate",
            body = SuccessEnvelope<MonthSummary>,
        ),
        (
            status = 403,
            description = "`PERMISSION_DENIED`: the token's role does not grant the permission; `PLAN_REQUIRED`: the month is older than the one before the current one, and the token's plan does not include it",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: `month` is missing, or is no month",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_month(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedQuery(query): ValidatedQuery<MonthQuery>,
) -> ApiResult<MonthSummary> {
    let input = query.into_input(&principal)?;
    let flows = use_cases.get_month.execute(input).await?;
    let summary = MonthSummary::of(input.month, flows);
    Ok(ApiSuccess::ok("Month read", summary))
}

/// Everything Home shows of the signed-in person's capital, in one request.
///
/// An investment that follows an instrument with a quote less than 7 days old counts at its market
/// price, in every figure of today; any other, at what its movements give it.
///
/// A person who has never held anything gets every figure at `0.00`, every change `null` and empty
/// lists.
#[utoipa::path(
    get,
    path = "/dashboard",
    tag = "capital",
    responses(
        (
            status = 200,
            description = "The capital of today in every currency with a rate, its changes, the holdings and the latest activity",
            body = SuccessEnvelope<Dashboard>,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_dashboard(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Dashboard> {
    let dashboard = use_cases.get_dashboard.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Dashboard read", dashboard.into()))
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
/// accounts that are not archived, and makes at most 200: archiving one makes room among the 50,
/// never among the 200. One sent again under its `id` is opened once: when no answer came, or a 503
/// did, send the same body again.
#[utoipa::path(
    post,
    path = "/accounts",
    tag = "capital",
    request_body = NewAccount,
    responses(
        (
            status = 200,
            description = "An earlier try had opened it: the account as it is now, archived or \
                           not, and nothing changed",
            body = SuccessEnvelope<Account>,
        ),
        (status = 201, description = "The account opened", body = SuccessEnvelope<Account>),
        (
            status = 409,
            description = "`ACCOUNT_LIMIT_REACHED`: the person holds 50 accounts that are not archived \
                           already, or 200 in all; `RECORD_ID_TAKEN`: the `id` is of another record; \
                           `RECORD_DELETED`: it is of one the person deleted",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, an \
                           institution for cash or none for another kind included, or a new `id` \
                           was made over 90 days ago or over a day ahead",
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
    let account = use_cases.create_account.execute(input).await;
    made::answer(account, "Account opened")
}

/// Changes an account's name, institution and balance.
///
/// Its kind and its currency never change. A `balance` of `null` stays as it is.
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
            status = 409,
            description = "`BALANCE_OUT_OF_RANGE`: with that balance, what the account held before anything moved it would pass the largest amount kept",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule; `INSTITUTION_NOT_ALLOWED`: an institution for cash, or none for another kind; `BALANCE_NOT_ALLOWED`: a balance below 0 for an account that is no credit card",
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

/// The signed-in person's investments that are not archived.
///
/// One that follows an instrument with a quote less than 7 days old is worth its quantity at that
/// price, and says so in `valuedBy`; any other, what its movements give it.
#[utoipa::path(
    get,
    path = "/investments",
    tag = "capital",
    responses(
        (
            status = 200,
            description = "The investments, oldest first",
            body = SuccessEnvelope<Investments>,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_investments(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Investments> {
    let investments = use_cases
        .list_investments
        .execute(principal.user_id)
        .await?;
    Ok(ApiSuccess::ok("Investments read", investments.into()))
}

/// Opens an investment, which holds nothing yet.
///
/// Its movements say what it holds. A person holds at most 50 investments that are not archived,
/// and makes at most 200 in all.
/// One sent again under its `id` is opened once: when no answer came, or a 503 did, send the same
/// body again.
/// It may follow an instrument of the catalog of its class and its currency.
///
/// Whatever it follows, it is answered at what its
/// movements give it, `valuedBy` `entered`; `GET /investments` gives the market's value.
#[utoipa::path(
    post,
    path = "/investments",
    tag = "capital",
    request_body = NewInvestment,
    responses(
        (
            status = 200,
            description = "An earlier try had opened it: the investment as it is now, archived or \
                           not, and nothing changed",
            body = SuccessEnvelope<Investment>,
        ),
        (status = 201, description = "The investment opened", body = SuccessEnvelope<Investment>),
        (
            status = 409,
            description = "`INVESTMENT_LIMIT_REACHED`: the person holds 50 investments that are not \
                           archived already, or 200 in all; `RECORD_ID_TAKEN`: the `id` is of another record; `RECORD_DELETED`: it \
                           is of one the person deleted",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, or a \
                           new `id` was made over 90 days ago or over a day ahead; \
                           `INSTRUMENT_NOT_LINKABLE`: the instrument is not listed, or not of \
                           the investment's class and currency, or the investment is a `bank`",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn create_investment(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewInvestment>,
) -> ApiResult<Investment> {
    let input = body.into_input(principal.user_id)?;
    let investment = use_cases.create_investment.execute(input).await;
    made::answer(investment, "Investment opened")
}

/// Changes an investment's name, institution and instrument.
///
/// Its class and its currency never change, and its figures follow from its movements alone. The
/// instrument it follows already is kept though the catalog no longer lists it.
///
/// Whatever it follows, it is answered at what its
/// movements give it, `valuedBy` `entered`; `GET /investments` gives the market's value.
#[utoipa::path(
    put,
    path = "/investments/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The investment's id")),
    request_body = InvestmentUpdate,
    responses(
        (
            status = 200,
            description = "The investment as changed",
            body = SuccessEnvelope<Investment>,
        ),
        (
            status = 404,
            description = "`INVESTMENT_NOT_FOUND`: the person has no investment of that id that \
                           is not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule; \
                           `INSTRUMENT_NOT_LINKABLE`: an instrument other than the one it \
                           follows that is not listed, or not of the investment's class and \
                           currency, or the investment is a `bank`",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn update_investment(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<InvestmentUpdate>,
) -> ApiResult<Investment> {
    let input = body.into_input(principal.user_id, InvestmentId::from_uuid(id))?;
    let investment = use_cases.update_investment.execute(input).await?;
    Ok(ApiSuccess::ok("Investment changed", investment.into()))
}

/// Archives an investment that holds nothing.
///
/// It is no longer listed, changed or given movements, and its movements are kept.
#[utoipa::path(
    post,
    path = "/investments/{id}/archive",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The investment's id")),
    responses(
        (
            status = 200,
            description = "The investment is archived",
            body = SuccessEnvelope<NoData>,
        ),
        (
            status = 404,
            description = "`INVESTMENT_NOT_FOUND`: the person has no investment of that id that \
                           is not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`INVESTMENT_NOT_EMPTY`: the investment still holds something",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn archive_investment(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    let input = ArchiveInvestmentInput {
        user: principal.user_id,
        id: InvestmentId::from_uuid(id),
    };
    use_cases.archive_investment.execute(input).await?;
    Ok(ApiSuccess::ok("Investment archived", NoData))
}

/// A page of an investment's movements, newest first.
///
/// The movements of one instant come in the order of their ids, the highest first.
#[utoipa::path(
    get,
    path = "/investments/{id}/movements",
    tag = "capital",
    params(
        ("id" = String, Path, format = "uuid", description = "The investment's id"),
        (
            "limit" = Option<u32>,
            Query,
            minimum = 1,
            maximum = 50,
            description = "How many movements at most, 20 when left out",
        ),
        (
            "after" = Option<String>,
            Query,
            description = "The `next` of the page before, as it was given; the newest movements \
                           when left out",
        ),
    ),
    responses(
        (status = 200, description = "The page", body = SuccessEnvelope<Movements>),
        (
            status = 404,
            description = "`INVESTMENT_NOT_FOUND`: the person has no investment of that id that \
                           is not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: `limit` is not 1 to 50, or `after` is not the \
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
async fn list_movements(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedQuery(page): ValidatedQuery<MovementPage>,
) -> ApiResult<Movements> {
    let input = page.into_input(principal.user_id, InvestmentId::from_uuid(id))?;
    let movements = use_cases.list_movements.execute(input).await?;
    Ok(ApiSuccess::ok("Movements read", movements.into()))
}

/// Records a movement of an investment.
///
/// The investment's figures follow from all its movements in the order of their dates, so one
/// dated in the past counts where its date puts it. Movements dated at one instant count in the
/// order their ids were made: date each with its own, so that a sale never counts before its buy. An investment holds at most 5,000 movements.
///
/// With an `account`, its balance moves too, whatever the date: a `buy` and a `deposit` take from it,
/// and may leave it below zero; a `sell` and a `withdrawal` bring to it. So the
/// money is not counted twice, in the account and in the investment. A fee is an expense of its own. Without one, no account moves.
///
/// A movement sent again under its `id` is recorded once: when no answer came, or a 503 did, send the
/// same body again.
///
/// Whatever the investment follows, it is answered at what its
/// movements give it, `valuedBy` `entered`; `GET /investments` gives the market's value.
#[utoipa::path(
    post,
    path = "/investments/{id}/movements",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The investment's id")),
    request_body = NewMovement,
    responses(
        (
            status = 200,
            description = "An earlier try had recorded it: the movement, its investment and its account \
                           as they are now, and nothing changed",
            body = SuccessEnvelope<MovementRecorded>,
        ),
        (
            status = 201,
            description = "The movement recorded, its investment and its account",
            body = SuccessEnvelope<MovementRecorded>,
        ),
        (
            status = 404,
            description = "`INVESTMENT_NOT_FOUND`: the person has no investment of that id that \
                           is not archived; `ACCOUNT_NOT_FOUND`: nor an account of the id of \
                           `account`",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`HOLDING_WOULD_BE_NEGATIVE`: at some date the investment would hold \
                           less than nothing; `HOLDING_OUT_OF_RANGE`: what it would hold or be \
                           worth is larger than its figures can say; `MOVEMENT_LIMIT_REACHED`: \
                           the investment holds 5,000 movements already, or the person \
                           deleted 100,000 records, of any kind, in the last 91 days; `BALANCE_OUT_OF_RANGE`: \
                           the account's balance would be larger than its figure can say; \
                           `RECORD_ID_TAKEN`: the `id` is of another record; `RECORD_DELETED`: the \
                           person deleted the movement of that `id`",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing, breaks its rule or is a \
                           figure, or an account, the kind does not carry, or a new `id` was made \
                           over 90 days ago or over a day ahead; \
                           `MOVEMENT_KIND_NOT_ALLOWED`: the investment's class does not take the \
                           kind; `CONVERTED_AMOUNT_NOT_VALID`: the account is in another currency \
                           than the investment and `account.amount` is missing, or in the same and \
                           it was sent; \
                           `MOVEMENT_DATE_NOT_VALID`: the date is in the future or before 1900",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn record_movement(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<NewMovement>,
) -> ApiResult<MovementRecorded> {
    let input = body.into_input(principal.user_id, InvestmentId::from_uuid(id))?;
    let recorded = use_cases.record_movement.execute(input).await;
    made::answer(recorded, "Movement recorded")
}

/// Deletes a movement of an investment.
///
/// The investment's figures follow from the movements left. To replace a buy whose units were sold
/// later, record the right one first, then delete the wrong one: without either, the sale would
/// leave less than nothing. Movements of one instant count in the order of their ids, which carry
/// when the app made them, so a buy made after a sale, at the sale's own instant, counts after it.
///
/// The account it named gets back what the movement moved, whatever its balance then is. One
/// archived since stays at zero.
///
/// Whatever the investment follows, it is answered at what its
/// movements give it, `valuedBy` `entered`; `GET /investments` gives the market's value.
#[utoipa::path(
    delete,
    path = "/investments/{id}/movements/{movementId}",
    tag = "capital",
    params(
        ("id" = String, Path, format = "uuid", description = "The investment's id"),
        ("movementId" = String, Path, format = "uuid", description = "The movement's id"),
    ),
    responses(
        (
            status = 200,
            description = "The investment and the account without the movement",
            body = SuccessEnvelope<MovementDeleted>,
        ),
        (
            status = 404,
            description = "`INVESTMENT_NOT_FOUND`: the person has no investment of that id that \
                           is not archived; `MOVEMENT_NOT_FOUND`: the investment has no movement \
                           of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`HOLDING_WOULD_BE_NEGATIVE`: without the movement, at some date the \
                           investment would hold less than nothing; `HOLDING_OUT_OF_RANGE`: \
                           without it, what the investment holds or is worth would be larger \
                           than its figures can say; `BALANCE_OUT_OF_RANGE`: nor could the \
                           account's balance",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn delete_movement(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id, movement_id]): PathIds<2>,
) -> ApiResult<MovementDeleted> {
    let input = DeleteMovementInput {
        user: principal.user_id,
        investment: InvestmentId::from_uuid(id),
        movement: MovementId::from_uuid(movement_id),
    };
    let left = use_cases.delete_movement.execute(input).await?;
    Ok(ApiSuccess::ok("Movement deleted", left.into()))
}

/// The categories an income or an expense may name: the ones everyone has, and the person's own.
///
/// The archived ones are there too, marked, so that whatever names one can be shown.
#[utoipa::path(
    get,
    path = "/categories",
    tag = "capital",
    responses(
        (status = 200, description = "The categories", body = SuccessEnvelope<Categories>),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_categories(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Categories> {
    let categories = use_cases.list_categories.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Categories read", categories.into()))
}

/// Creates a category of the person's own.
///
/// A person holds at most 30 that are not archived, of both kinds together, and makes at most 200:
/// archiving one makes room among the 30, never among the 200.
#[utoipa::path(
    post,
    path = "/categories",
    tag = "capital",
    request_body = NewCategory,
    responses(
        (status = 201, description = "The category created", body = SuccessEnvelope<Category>),
        (
            status = 409,
            description = "`CATEGORY_LIMIT_REACHED`: the person holds 30 categories that are not \
                           archived already, or 200 in all; \
                           `CATEGORY_NAME_TAKEN`: one of that kind that is not archived has the \
                           name, in any case",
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
async fn create_category(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewCategory>,
) -> ApiResult<Category> {
    let input = body.into_input(principal.user_id)?;
    let category = use_cases.create_category.execute(input).await?;
    Ok(ApiSuccess::created("Category created", category.into()))
}

/// Renames a category of the person's own.
///
/// Its kind never changes. What names the category shows the new name.
#[utoipa::path(
    put,
    path = "/categories/{id}",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The category's id")),
    request_body = CategoryUpdate,
    responses(
        (status = 200, description = "The category as renamed", body = SuccessEnvelope<Category>),
        (
            status = 404,
            description = "`CATEGORY_NOT_FOUND`: the person made no category of that id that is not \
                           archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`CATEGORY_NAME_TAKEN`: another of its kind that is not archived has the \
                           name, in any case",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the name is missing or breaks its rule",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn rename_category(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<CategoryUpdate>,
) -> ApiResult<Category> {
    let input = body.into_input(principal.user_id, CategoryId::from_uuid(id))?;
    let category = use_cases.rename_category.execute(input).await?;
    Ok(ApiSuccess::ok("Category renamed", category.into()))
}

/// Archives a category of the person's own.
///
/// It stays in the list, marked, and whatever names it keeps it. It takes nothing new, its name is
/// free again, and its id answers `CATEGORY_NOT_FOUND` to every change from then on.
#[utoipa::path(
    post,
    path = "/categories/{id}/archive",
    tag = "capital",
    params(("id" = String, Path, format = "uuid", description = "The category's id")),
    responses(
        (status = 200, description = "The category is archived", body = SuccessEnvelope<NoData>),
        (
            status = 404,
            description = "`CATEGORY_NOT_FOUND`: the person made no category of that id that is not \
                           archived",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`CAPITAL_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn archive_category(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    let input = ArchiveCategoryInput {
        user: principal.user_id,
        id: CategoryId::from_uuid(id),
    };
    use_cases.archive_category.execute(input).await?;
    Ok(ApiSuccess::ok("Category archived", NoData))
}
