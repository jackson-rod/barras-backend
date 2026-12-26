//! The routes of goals, over the module's use cases (BAR-50 spec §3.9; BAR-51 plan).

use std::sync::Arc;

use axum::extract::State;
use barras_goals::application::{
    AchieveGoal, CloseGoal, CreateGoal, DeleteContribution, DeleteContributionInput, EditGoal,
    GetGoal, ListContributions, ListGoals, MoveMoney, RecordContribution,
};
use barras_goals::domain::claim::Made;
use barras_goals::domain::contribution::ContributionId;
use barras_goals::domain::errors::{GoalsError as E, RefusedIds};
use barras_goals::domain::goal::GoalId;
use barras_goals::domain::measured::MeasuredGoal;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::dto::{
    ContributionPage, Contributions, Goal, GoalPage, GoalUpdate, Goals, NewContribution, NewGoal,
    NewMove,
};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson, ValidatedQuery};
use crate::made;
use crate::router::{Access, ApiRouter};

/// The use cases the routes of goals call, which the composition root builds.
pub struct GoalsUseCases {
    pub list: ListGoals,
    pub create: CreateGoal,
    pub get: GetGoal,
    pub edit: EditGoal,
    pub achieve: AchieveGoal,
    pub close: CloseGoal,
    pub contributions: ListContributions,
    pub record: RecordContribution,
    pub move_money: MoveMoney,
    pub delete: DeleteContribution,
}

type Shared = Arc<GoalsUseCases>;

/// The routes of goals, over `use_cases`.
pub fn goals_routes(use_cases: GoalsUseCases) -> ApiRouter {
    goal_routes()
        .merge(contribution_routes())
        .with_state(Arc::new(use_cases))
}

fn goal_routes() -> ApiRouter<Shared> {
    let read = || Access::to(Permission::GoalsRead);
    let write = || Access::to(Permission::GoalsWrite);
    ApiRouter::new()
        .route(
            routes!(list_goals),
            read(),
            &[ApiError::VALIDATION_FAILED, E::UNAVAILABLE],
        )
        .route(
            routes!(create_goal),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::GOAL_DATE_NOT_VALID,
                E::GOAL_LIMIT_REACHED,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(get_goal),
            read(),
            &[E::GOAL_NOT_FOUND, E::UNAVAILABLE],
        )
        .route(
            routes!(update_goal),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::GOAL_NOT_FOUND,
                E::GOAL_CLOSED,
                E::GOAL_DATE_NOT_VALID,
                E::GOAL_LIMIT_REACHED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(achieve_goal),
            write(),
            &[E::GOAL_NOT_FOUND, E::GOAL_CLOSED, E::UNAVAILABLE],
        )
        .route(
            routes!(close_goal),
            write(),
            &[E::GOAL_NOT_FOUND, E::UNAVAILABLE],
        )
}

fn contribution_routes() -> ApiRouter<Shared> {
    let read = || Access::to(Permission::GoalsRead);
    let write = || Access::to(Permission::GoalsWrite);
    ApiRouter::new()
        .route(
            routes!(list_contributions),
            read(),
            &[
                ApiError::VALIDATION_FAILED,
                E::GOAL_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(record_contribution),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::GOAL_ACHIEVED,
                E::GOAL_NOT_FOUND,
                E::GOAL_CLOSED,
                E::PLACE_NOT_FOUND,
                E::PLACE_NOT_ALLOWED,
                E::MONEY_NOT_THERE,
                E::MONEY_OUT_OF_RANGE,
                E::PLACE_LIMIT_REACHED,
                E::CONVERTED_AMOUNT_NOT_VALID,
                E::CONTRIBUTION_DATE_NOT_VALID,
                E::CONTRIBUTION_LIMIT_REACHED,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(move_money),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::GOAL_NOT_FOUND,
                E::GOAL_CLOSED,
                E::PLACE_NOT_FOUND,
                E::PLACE_NOT_ALLOWED,
                E::MONEY_NOT_THERE,
                E::MONEY_OUT_OF_RANGE,
                E::PLACE_LIMIT_REACHED,
                E::CONVERTED_AMOUNT_NOT_VALID,
                E::CONTRIBUTION_DATE_NOT_VALID,
                E::CONTRIBUTION_LIMIT_REACHED,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(delete_contribution),
            write(),
            &[
                E::GOAL_NOT_FOUND,
                E::GOAL_CLOSED,
                E::CONTRIBUTION_NOT_FOUND,
                E::MONEY_NOT_THERE,
                E::MONEY_OUT_OF_RANGE,
                E::PLACE_LIMIT_REACHED,
                E::GOAL_LIMIT_REACHED,
                E::UNAVAILABLE,
            ],
        )
}

/// The goal of a write that makes a record once, under the ids the app gave it.
fn answer(made: Result<Made<MeasuredGoal>, E>, message: &'static str) -> ApiResult<Goal> {
    made::answer(made, message, |error| match error {
        E::RecordIdNotValid => &["id"],
        E::MoveIdNotValid(RefusedIds::From) => &[NewMove::TAKE_BACK_ID],
        E::MoveIdNotValid(RefusedIds::To) => &[NewMove::ADD_ID],
        E::MoveIdNotValid(RefusedIds::Both) => &[NewMove::TAKE_BACK_ID, NewMove::ADD_ID],
        _ => &[],
    })
}

/// A page of the person's goals of one state, newest first, and the summary of the active ones.
///
/// A page holds 50, so all the active goals come in one. The summary is of the active goals whatever
/// the state asked for.
#[utoipa::path(
    get,
    path = "/goals",
    tag = "goals",
    params(
        (
            "state" = Option<String>,
            Query,
            description = "`active`, `achieved` or `closed`; `active` when left out",
        ),
        (
            "cursor" = Option<String>,
            Query,
            description = "The `nextCursor` of the page before, as it was given, with the same \
                           `state`; the newest when left out",
        ),
    ),
    responses(
        (
            status = 200,
            description = "The goals",
            body = SuccessEnvelope<Goals>,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: `state` is not one of the states, or `cursor` is \
                           not the `nextCursor` of a page",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_goals(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    ValidatedQuery(page): ValidatedQuery<GoalPage>,
) -> ApiResult<Goals> {
    let input = page.into_input(principal.user_id)?;
    let goals = use_cases.list.execute(input).await?;
    Ok(ApiSuccess::ok("Goals read", goals.into()))
}

/// Creates a goal: how much the person wants to save, and by when if they say so.
///
/// One sent again under its `id` is created once: when no answer came, or a 503 did, send the same
/// body again. A person has at most 50 active goals, and 1,000 in all.
#[utoipa::path(
    post,
    path = "/goals",
    tag = "goals",
    request_body = NewGoal,
    responses(
        (
            status = 200,
            description = "An earlier try had created it: the goal as it is now, and nothing \
                           changed",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 201,
            description = "The goal created",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 409,
            description = "`GOAL_LIMIT_REACHED`: the person has 50 active goals, or 1,000 in \
                           all; `RECORD_ID_TAKEN`: the `id` is of another record; \
                           `RECORD_DELETED`: the person deleted the record of that `id`",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, or a new \
                           `id` was made over 90 days ago or over a day ahead; \
                           `GOAL_DATE_NOT_VALID`: `dueOn` is not after today in the person's \
                           time zone",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn create_goal(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewGoal>,
) -> ApiResult<Goal> {
    let input = body.into_input(principal.user_id)?;
    let made = use_cases.create.execute(input).await;
    answer(made, "Goal created")
}

/// One goal of the person's, whatever its state.
#[utoipa::path(
    get,
    path = "/goals/{id}",
    tag = "goals",
    params(("id" = String, Path, format = "uuid", description = "The goal's id")),
    responses(
        (
            status = 200,
            description = "The goal",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 404,
            description = "`GOAL_NOT_FOUND`: the person has no goal of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_goal(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<Goal> {
    let id = GoalId::from_uuid(id);
    let goal = use_cases.get.execute(principal.user_id, id).await?;
    Ok(ApiSuccess::ok("Goal read", goal.into()))
}

/// Changes a goal's name, its target and its date.
///
/// An active goal becomes achieved when the new target is not over what is saved, and an achieved one
/// active again when it is raised above what is saved.
#[utoipa::path(
    put,
    path = "/goals/{id}",
    tag = "goals",
    params(("id" = String, Path, format = "uuid", description = "The goal's id")),
    request_body = GoalUpdate,
    responses(
        (
            status = 200,
            description = "The goal as it is now",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 404,
            description = "`GOAL_NOT_FOUND`: the person has no goal of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`GOAL_CLOSED`: the goal is closed, for good; `GOAL_LIMIT_REACHED`: it \
                           would be active again, past the 50 a person may have",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule; \
                           `GOAL_DATE_NOT_VALID`: `dueOn` changes and is not after today in the \
                           person's time zone",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn update_goal(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<GoalUpdate>,
) -> ApiResult<Goal> {
    let input = body.into_input(principal.user_id, GoalId::from_uuid(id))?;
    let goal = use_cases.edit.execute(input).await?;
    Ok(ApiSuccess::ok("Goal changed", goal.into()))
}

/// Marks a goal as achieved, short of its target or not.
///
/// One that is achieved already stays as it is, and answers the same.
#[utoipa::path(
    post,
    path = "/goals/{id}/achieve",
    tag = "goals",
    params(("id" = String, Path, format = "uuid", description = "The goal's id")),
    responses(
        (
            status = 200,
            description = "The goal, achieved",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 404,
            description = "`GOAL_NOT_FOUND`: the person has no goal of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`GOAL_CLOSED`: the goal is closed, for good",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn achieve_goal(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<Goal> {
    let id = GoalId::from_uuid(id);
    let goal = use_cases.achieve.execute(principal.user_id, id).await?;
    Ok(ApiSuccess::ok("Goal achieved", goal.into()))
}

/// Closes a goal for good: its money is no longer set aside.
///
/// No account and no investment changes. One that is closed already answers the same.
#[utoipa::path(
    post,
    path = "/goals/{id}/close",
    tag = "goals",
    params(("id" = String, Path, format = "uuid", description = "The goal's id")),
    responses(
        (
            status = 200,
            description = "The goal is closed",
            body = SuccessEnvelope<NoData>,
        ),
        (
            status = 404,
            description = "`GOAL_NOT_FOUND`: the person has no goal of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn close_goal(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    let id = GoalId::from_uuid(id);
    use_cases.close.execute(principal.user_id, id).await?;
    Ok(ApiSuccess::ok("Goal closed", NoData))
}

/// A page of what the person set aside for a goal and took back, newest first.
///
/// A page holds 50. Those of one instant come in the order of their ids, the highest first.
#[utoipa::path(
    get,
    path = "/goals/{id}/contributions",
    tag = "goals",
    params(
        ("id" = String, Path, format = "uuid", description = "The goal's id"),
        (
            "cursor" = Option<String>,
            Query,
            description = "The `nextCursor` of the page before, as it was given; the newest when \
                           left out",
        ),
    ),
    responses(
        (
            status = 200,
            description = "The page",
            body = SuccessEnvelope<Contributions>,
        ),
        (
            status = 404,
            description = "`GOAL_NOT_FOUND`: the person has no goal of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: `cursor` is not the `nextCursor` of a page",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn list_contributions(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedQuery(page): ValidatedQuery<ContributionPage>,
) -> ApiResult<Contributions> {
    let input = page.into_input(principal.user_id, GoalId::from_uuid(id))?;
    let page = use_cases.contributions.execute(input).await?;
    Ok(ApiSuccess::ok("Contributions read", page.into()))
}

/// Sets money aside for a goal, or takes it back.
///
/// It moves no money: it says that part of what an account or an investment holds is for the goal,
/// so no balance, no month and no budget changes. The one that reaches the target makes the goal
/// achieved. One sent again under its `id` is recorded once: when no answer came, or a 503 did, send
/// the same body again.
#[utoipa::path(
    post,
    path = "/goals/{id}/contributions",
    tag = "goals",
    params(("id" = String, Path, format = "uuid", description = "The goal's id")),
    request_body = NewContribution,
    responses(
        (
            status = 200,
            description = "An earlier try had recorded it: the goal as it is now, and nothing \
                           changed",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 201,
            description = "The contribution recorded: the goal with it",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 404,
            description = "`GOAL_NOT_FOUND`: the person has no goal of that id; \
                           `GOAL_PLACE_NOT_FOUND`: the person has no account and no investment \
                           of that id, or it is archived and would receive money",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`GOAL_CLOSED`: the goal is closed, for good; `GOAL_ACHIEVED`: an \
                           achieved goal takes no `add`; `GOAL_MONEY_NOT_THERE`: the goal has \
                           less in the place than it takes; `GOAL_MONEY_OUT_OF_RANGE`: the goal \
                           would have more than an amount can say; \
                           `GOAL_PLACE_LIMIT_REACHED`: its money would be in more than 20 places; \
                           `CONTRIBUTION_LIMIT_REACHED`: \
                           the person keeps 10,000 contributions, or deleted 100,000 records, of \
                           any kind, in the last 91 days; `RECORD_ID_TAKEN`: the `id` is of \
                           another record; `RECORD_DELETED`: the person deleted the contribution \
                           of that `id`",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, or a new \
                           `id` was made over 90 days ago or over a day ahead; \
                           `GOAL_PLACE_NOT_ALLOWED`: the place is a credit card; \
                           `CONVERTED_AMOUNT_NOT_VALID`: the place is in another currency than \
                           the goal and `placeAmount` is missing, or in the same and it was \
                           sent; `CONTRIBUTION_DATE_NOT_VALID`: the date is in the future or \
                           before 1900",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn record_contribution(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<NewContribution>,
) -> ApiResult<Goal> {
    let input = body.into_input(principal.user_id, GoalId::from_uuid(id))?;
    let made = use_cases.record.execute(input).await;
    answer(made, "Contribution recorded")
}

/// Moves a goal's money from one place to another: a `take_back` and an `add`, recorded together.
///
/// What is saved stays the same, and so does the state, so an achieved goal takes one too. No
/// account and no investment changes. One sent again under its two ids is recorded once, as a
/// contribution is.
#[utoipa::path(
    post,
    path = "/goals/{id}/moves",
    tag = "goals",
    params(("id" = String, Path, format = "uuid", description = "The goal's id")),
    request_body = NewMove,
    responses(
        (
            status = 200,
            description = "An earlier try had recorded it: the goal as it is now, and nothing \
                           changed",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 201,
            description = "The move recorded: the goal with it",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 404,
            description = "`GOAL_NOT_FOUND`: the person has no goal of that id; \
                           `GOAL_PLACE_NOT_FOUND`: the person has no account and no investment \
                           of that id, or it is archived and would receive money",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`GOAL_CLOSED`: the goal is closed, for good; `GOAL_MONEY_NOT_THERE`: \
                           the goal has less in the place than it takes; \
                           `GOAL_MONEY_OUT_OF_RANGE`: the goal would have more than an amount \
                           can say; \
                           `GOAL_PLACE_LIMIT_REACHED`: its money would be in more than 20 places; \
                           `CONTRIBUTION_LIMIT_REACHED`: the person keeps 10,000 \
                           contributions, or deleted 100,000 records, of any kind, in the last \
                           91 days, and a move is two; `RECORD_ID_TAKEN`: the `takeBackId` or \
                           the `addId` is of another record; `RECORD_DELETED`: the person \
                           deleted the contribution of that `takeBackId` or the `addId`",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, both \
                           places or both ids are one, or a new id was made over 90 days ago or \
                           over a day ahead; `GOAL_PLACE_NOT_ALLOWED`: a place is a credit card; \
                           `CONVERTED_AMOUNT_NOT_VALID`: a place is in another currency than the \
                           goal and its amount is missing, or in the same and it was sent; \
                           `CONTRIBUTION_DATE_NOT_VALID`: the date is in the future or before \
                           1900",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn move_money(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<NewMove>,
) -> ApiResult<Goal> {
    let input = body.into_input(principal.user_id, GoalId::from_uuid(id))?;
    let made = use_cases.move_money.execute(input).await;
    answer(made, "Money moved")
}

/// Deletes a contribution, and the other half of a move with one of its halves.
///
/// An achieved goal is active again when money added to it, and not by a move, is deleted and that
/// leaves it under its target, unless the person marked it by hand. A `CONTRIBUTION_NOT_FOUND` after a
/// 503 means that the first try deleted it.
#[utoipa::path(
    delete,
    path = "/goals/{id}/contributions/{contributionId}",
    tag = "goals",
    params(
        ("id" = String, Path, format = "uuid", description = "The goal's id"),
        (
            "contributionId" = String,
            Path,
            format = "uuid",
            description = "The contribution's id",
        ),
    ),
    responses(
        (
            status = 200,
            description = "The goal without it",
            body = SuccessEnvelope<Goal>,
        ),
        (
            status = 404,
            description = "`GOAL_NOT_FOUND`: the person has no goal of that id; \
                           `CONTRIBUTION_NOT_FOUND`: the goal has no contribution of that id",
            body = ErrorEnvelope,
        ),
        (
            status = 409,
            description = "`GOAL_CLOSED`: the goal is closed, for good; `GOAL_MONEY_NOT_THERE`: \
                           the goal would be left with less than nothing in the place; \
                           `GOAL_MONEY_OUT_OF_RANGE`: the goal would have more than an amount \
                           can say; \
                           `GOAL_PLACE_LIMIT_REACHED`: its money would be in more than 20 places; \
                           `GOAL_LIMIT_REACHED`: the goal would be active again, past \
                           the 50 a person may have",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`GOALS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn delete_contribution(
    State(use_cases): State<Shared>,
    Bearer(principal): Bearer,
    PathIds([id, contribution]): PathIds<2>,
) -> ApiResult<Goal> {
    let input = DeleteContributionInput {
        user: principal.user_id,
        goal: GoalId::from_uuid(id),
        id: ContributionId::from_uuid(contribution),
    };
    let goal = use_cases.delete.execute(input).await?;
    Ok(ApiSuccess::ok("Contribution deleted", goal.into()))
}
