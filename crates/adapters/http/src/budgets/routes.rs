//! The routes of budgets, over the module's use cases (BAR-43 spec §3.6, §3.14; BAR-45 plan).

use std::sync::Arc;

use axum::extract::State;
use barras_budgets::application::{
    CreateBudget, DeleteBudget, DeleteBudgetInput, GetStart, ListBudgets, UpdateBudget,
};
use barras_budgets::domain::budget::BudgetId;
use barras_budgets::domain::errors::BudgetsError as E;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::dto::{Budget, BudgetStart, BudgetUpdate, Budgets, NewBudget};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson};
use crate::router::{Access, ApiRouter};

/// The use cases the routes of budgets call, which the composition root builds.
pub struct BudgetsUseCases {
    pub list: ListBudgets,
    pub start: GetStart,
    pub create: CreateBudget,
    pub update: UpdateBudget,
    pub delete: DeleteBudget,
}

type Shared = Arc<BudgetsUseCases>;

/// The routes of budgets, over `use_cases`.
pub fn budgets_routes(use_cases: BudgetsUseCases) -> ApiRouter {
    let read = || Access::to(Permission::BudgetsRead);
    let write = || Access::to(Permission::BudgetsWrite);
    ApiRouter::new()
        .route(routes!(list_budgets), read(), &[E::UNAVAILABLE])
        .route(routes!(get_start), read(), &[E::UNAVAILABLE])
        .route(
            routes!(create_budget),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::CATEGORY_NOT_FOUND,
                E::BUDGET_EXISTS,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(update_budget),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::BUDGET_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(delete_budget),
            write(),
            &[E::BUDGET_NOT_FOUND, E::UNAVAILABLE],
        )
        .with_state(Arc::new(use_cases))
}

/// The person's budgets, each with how it is going.
///
/// The progress is that of the current month or the current week in the person's time zone. A past
/// one has none, since the limit may have been another. A budget on an archived category is there
/// too, until the person deletes it.
#[utoipa::path(
    get,
    path = "/budgets",
    tag = "budgets",
    responses(
        (status = 200, description = "The budgets", body = SuccessEnvelope<Budgets>),
        (
            status = 503,
            description = "`BUDGETS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_budgets(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
) -> ApiResult<Budgets> {
    let budgets = use_cases.list.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Budgets read", budgets.into()))
}

/// What a first budget may start from: what the person already said at the onboarding.
///
/// It is arithmetic on their own answers, and creates nothing: they save the budgets they want.
#[utoipa::path(
    get,
    path = "/budgets/start",
    tag = "budgets",
    responses(
        (
            status = 200,
            description = "The start; what the onboarding lacks is `null`",
            body = SuccessEnvelope<BudgetStart>,
        ),
        (
            status = 503,
            description = "`BUDGETS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_start(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
) -> ApiResult<BudgetStart> {
    let start = use_cases.start.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Start read", start.into()))
}

/// Creates a budget: a limit for each month or each week.
///
/// A person has at most one per category and period, and one per period for all expenses together.
#[utoipa::path(
    post,
    path = "/budgets",
    tag = "budgets",
    request_body = NewBudget,
    responses(
        (
            status = 201,
            description = "The budget created, with its progress",
            body = SuccessEnvelope<Budget>,
        ),
        (
            status = 404,
            description = "`CATEGORY_NOT_FOUND`: the person has no category of expenses of that id \
                           that is not archived",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`BUDGET_EXISTS`: the person has one on that category and period already",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`BUDGETS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn create_budget(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewBudget>,
) -> ApiResult<Budget> {
    let input = body.into_input(principal.user_id)?;
    let budget = use_cases.create.execute(input).await?;
    Ok(ApiSuccess::created("Budget created", budget.into()))
}

/// Changes a budget's limit and its currency, for the current period at once.
#[utoipa::path(
    put,
    path = "/budgets/{id}",
    tag = "budgets",
    params(("id" = String, Path, format = "uuid", description = "The budget's id")),
    request_body = BudgetUpdate,
    responses(
        (
            status = 200,
            description = "The budget as it is now, with its progress",
            body = SuccessEnvelope<Budget>,
        ),
        (
            status = 404,
            description = "`BUDGET_NOT_FOUND`: the person has no budget of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`BUDGETS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn update_budget(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<BudgetUpdate>,
) -> ApiResult<Budget> {
    let input = body.into_input(principal.user_id, BudgetId::from_uuid(id))?;
    let budget = use_cases.update.execute(input).await?;
    Ok(ApiSuccess::ok("Budget changed", budget.into()))
}

/// Deletes a budget for good. No expense changes.
#[utoipa::path(
    delete,
    path = "/budgets/{id}",
    tag = "budgets",
    params(("id" = String, Path, format = "uuid", description = "The budget's id")),
    responses(
        (status = 200, description = "The budget is gone", body = SuccessEnvelope<NoData>),
        (
            status = 404,
            description = "`BUDGET_NOT_FOUND`: the person has no budget of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`BUDGETS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn delete_budget(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    let input = DeleteBudgetInput {
        user: principal.user_id,
        id: BudgetId::from_uuid(id),
    };
    use_cases.delete.execute(input).await?;
    Ok(ApiSuccess::ok("Budget deleted", NoData))
}
