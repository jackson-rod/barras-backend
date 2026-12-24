//! The onboarding and settings routes (BAR-96 spec §3.13; BAR-19 plan S11; BAR-97 spec §3.13,
//! §3.14; BAR-43 spec §3.5).

use std::sync::Arc;

use axum::extract::State;
use barras_kernel::{Permission, UserId};
use barras_settings::application::{
    CompleteOnboarding, ForgetPushToken, ForgetPushTokenInput, GetOnboarding, GetSettings,
    KeepPushToken, ListOptions, MarkTourSeen, SaveName, SaveStep, SaveStepInput,
    SetDisplayCurrency, SetHomePeriod, SetLanguage, SetNotification, SetTimeZone,
};
use barras_settings::domain::errors::SettingsError as E;
use barras_settings::domain::step::StepAnswer;
use utoipa_axum::routes;

use super::dto::{
    Onboarding, OnboardingBudgetPlan, OnboardingFixedExpenses, OnboardingGoals, OnboardingIncome,
    OnboardingInstitutions, OnboardingName, OnboardingPreferences, OnboardingProgress, Options,
    Settings, SettingsDisplayCurrency, SettingsHomePeriod, SettingsLanguage, SettingsNotification,
    SettingsPushToken, SettingsTimeZone, SettingsTourSeen,
};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::ValidatedJson;
use crate::router::{Access, ApiRouter};

/// The use cases the onboarding and settings routes call, which the composition root builds.
pub struct SettingsUseCases {
    pub get_onboarding: GetOnboarding,
    pub save_name: SaveName,
    pub save_step: SaveStep,
    pub complete_onboarding: CompleteOnboarding,
    pub get_settings: GetSettings,
    pub set_display_currency: SetDisplayCurrency,
    pub set_language: SetLanguage,
    pub set_home_period: SetHomePeriod,
    pub set_time_zone: SetTimeZone,
    pub set_notification: SetNotification,
    pub mark_tour_seen: MarkTourSeen,
    pub keep_push_token: KeepPushToken,
    pub forget_push_token: ForgetPushToken,
    pub list_options: ListOptions,
}

type UseCases = State<Arc<SettingsUseCases>>;

/// The codes of a route that reads the database.
const READ: &[&str] = &[E::UNAVAILABLE];
/// The codes of a write whose body may break a rule.
const WRITE: &[&str] = &[ApiError::VALIDATION_FAILED, E::UNAVAILABLE];
/// The codes of a step of the onboarding after the first, which waits for the name.
const STEP: &[&str] = &[
    ApiError::VALIDATION_FAILED,
    E::NAME_REQUIRED,
    E::UNAVAILABLE,
];

/// The onboarding and settings routes, over `use_cases`.
pub fn settings_routes(use_cases: SettingsUseCases) -> ApiRouter {
    let read = || Access::to(Permission::SettingsRead);
    let write = || Access::to(Permission::SettingsWrite);
    ApiRouter::new()
        .route(routes!(get_onboarding), read(), READ)
        .route(routes!(save_name), write(), WRITE)
        .route(routes!(save_preferences), write(), STEP)
        .route(routes!(save_institutions), write(), STEP)
        .route(routes!(save_income), write(), STEP)
        .route(routes!(save_fixed_expenses), write(), STEP)
        .route(routes!(save_budget_plan), write(), STEP)
        .route(routes!(save_goals), write(), STEP)
        .route(
            routes!(complete_onboarding),
            write(),
            &[E::NAME_REQUIRED, E::UNAVAILABLE],
        )
        .route(routes!(get_settings), read(), READ)
        .route(routes!(set_display_currency), write(), WRITE)
        .route(routes!(set_language), write(), WRITE)
        .route(routes!(set_home_period), write(), WRITE)
        .route(routes!(set_time_zone), write(), WRITE)
        .route(routes!(set_notification), write(), WRITE)
        .route(routes!(mark_tour_seen), write(), WRITE)
        .route(routes!(keep_push_token), write(), WRITE)
        .route(routes!(forget_push_token), write(), READ)
        .route(routes!(list_options), read(), &[])
        .with_state(Arc::new(use_cases))
}

/// Saves the answer of a step after the first.
async fn save_step(
    use_cases: &SettingsUseCases,
    user: UserId,
    answer: StepAnswer,
) -> ApiResult<OnboardingProgress> {
    let progress = use_cases
        .save_step
        .execute(SaveStepInput { user, answer })
        .await?;
    Ok(ApiSuccess::ok("Step saved", progress.into()))
}

/// The signed-in person's onboarding, as far as they went.
#[utoipa::path(
    get,
    path = "/onboarding",
    tag = "settings",
    responses(
        (status = 200, description = "The onboarding as saved", body = SuccessEnvelope<Onboarding>),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_onboarding(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Onboarding> {
    let onboarding = use_cases.get_onboarding.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Onboarding read", onboarding.into()))
}

/// Saves onboarding's first step: the name and the phone number.
///
/// The account holds them, so `GET /api/v1/me` reads them back. The only step that cannot be
/// skipped: every other step waits for it.
#[utoipa::path(
    put,
    path = "/onboarding/name",
    tag = "settings",
    request_body = OnboardingName,
    responses(
        (status = 200, description = "The progress, at step 1 or past it", body = SuccessEnvelope<OnboardingProgress>),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the name is missing or not valid, or the phone number is not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn save_name(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<OnboardingName>,
) -> ApiResult<OnboardingProgress> {
    let progress = use_cases
        .save_name
        .execute(body.into_input(principal.user_id)?)
        .await?;
    Ok(ApiSuccess::ok("Name saved", progress.into()))
}

/// Saves onboarding's second step: the display currency and the interests.
#[utoipa::path(
    put,
    path = "/onboarding/preferences",
    tag = "settings",
    request_body = OnboardingPreferences,
    responses(
        (status = 200, description = "The progress, at step 2 or past it", body = SuccessEnvelope<OnboardingProgress>),
        (
            status = 409,
            description = "`ONBOARDING_NAME_REQUIRED`: the name is not saved yet",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a code is not offered, or a crypto is picked twice",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn save_preferences(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<OnboardingPreferences>,
) -> ApiResult<OnboardingProgress> {
    save_step(&use_cases, principal.user_id, body.into_answer()?).await
}

/// Saves onboarding's third step: the institutions the person uses.
#[utoipa::path(
    put,
    path = "/onboarding/institutions",
    tag = "settings",
    request_body = OnboardingInstitutions,
    responses(
        (status = 200, description = "The progress, at step 3 or past it", body = SuccessEnvelope<OnboardingProgress>),
        (
            status = 409,
            description = "`ONBOARDING_NAME_REQUIRED`: the name is not saved yet",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: an institution is not offered, or is picked twice",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn save_institutions(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<OnboardingInstitutions>,
) -> ApiResult<OnboardingProgress> {
    save_step(&use_cases, principal.user_id, body.into_answer()?).await
}

/// Saves onboarding's fourth step: the monthly income.
#[utoipa::path(
    put,
    path = "/onboarding/income",
    tag = "settings",
    request_body = OnboardingIncome,
    responses(
        (status = 200, description = "The progress, at step 4 or past it", body = SuccessEnvelope<OnboardingProgress>),
        (
            status = 409,
            description = "`ONBOARDING_NAME_REQUIRED`: the name is not saved yet",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing, the currency is not offered, or an amount is not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn save_income(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<OnboardingIncome>,
) -> ApiResult<OnboardingProgress> {
    save_step(&use_cases, principal.user_id, body.into_answer()?).await
}

/// Saves onboarding's fifth step: the fixed monthly expenses.
#[utoipa::path(
    put,
    path = "/onboarding/fixed-expenses",
    tag = "settings",
    request_body = OnboardingFixedExpenses,
    responses(
        (status = 200, description = "The progress, at step 5 or past it", body = SuccessEnvelope<OnboardingProgress>),
        (
            status = 409,
            description = "`ONBOARDING_NAME_REQUIRED`: the name is not saved yet",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a field is missing, a code is not offered or picked twice, or the total is not valid",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn save_fixed_expenses(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<OnboardingFixedExpenses>,
) -> ApiResult<OnboardingProgress> {
    save_step(&use_cases, principal.user_id, body.into_answer()?).await
}

/// Saves onboarding's sixth step: the budget plan.
#[utoipa::path(
    put,
    path = "/onboarding/budget-plan",
    tag = "settings",
    request_body = OnboardingBudgetPlan,
    responses(
        (status = 200, description = "The progress, at step 6 or past it", body = SuccessEnvelope<OnboardingProgress>),
        (
            status = 409,
            description = "`ONBOARDING_NAME_REQUIRED`: the name is not saved yet",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the plan is missing or not offered, or the shares break its rules",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn save_budget_plan(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<OnboardingBudgetPlan>,
) -> ApiResult<OnboardingProgress> {
    save_step(&use_cases, principal.user_id, body.into_answer()?).await
}

/// Saves onboarding's seventh step: the financial goals.
#[utoipa::path(
    put,
    path = "/onboarding/goals",
    tag = "settings",
    request_body = OnboardingGoals,
    responses(
        (status = 200, description = "The progress, at step 7", body = SuccessEnvelope<OnboardingProgress>),
        (
            status = 409,
            description = "`ONBOARDING_NAME_REQUIRED`: the name is not saved yet",
            body = ErrorEnvelope,
        ),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: a goal is not offered or picked twice, or there are not 1 to 4",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn save_goals(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<OnboardingGoals>,
) -> ApiResult<OnboardingProgress> {
    save_step(&use_cases, principal.user_id, body.into_answer()?).await
}

/// Completes the onboarding, whichever steps the person skipped.
///
/// Completing it again keeps the time of the first completion.
#[utoipa::path(
    post,
    path = "/onboarding/complete",
    tag = "settings",
    responses(
        (status = 200, description = "The progress, with its completion", body = SuccessEnvelope<OnboardingProgress>),
        (
            status = 409,
            description = "`ONBOARDING_NAME_REQUIRED`: the name is not saved yet",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn complete_onboarding(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<OnboardingProgress> {
    let progress = use_cases
        .complete_onboarding
        .execute(principal.user_id)
        .await?;
    Ok(ApiSuccess::ok("Onboarding completed", progress.into()))
}

/// The signed-in person's settings.
#[utoipa::path(
    get,
    path = "/settings",
    tag = "settings",
    responses(
        (status = 200, description = "The settings as they apply now", body = SuccessEnvelope<Settings>),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_settings(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Settings> {
    let settings = use_cases.get_settings.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Settings read", settings.into()))
}

/// Sets the currency the app shows amounts in.
#[utoipa::path(
    put,
    path = "/settings/display-currency",
    tag = "settings",
    request_body = SettingsDisplayCurrency,
    responses(
        (status = 200, description = "The settings, with the currency set", body = SuccessEnvelope<Settings>),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the currency is not offered",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn set_display_currency(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<SettingsDisplayCurrency>,
) -> ApiResult<Settings> {
    let settings = use_cases
        .set_display_currency
        .execute(body.into_input(principal.user_id)?)
        .await?;
    Ok(ApiSuccess::ok("Display currency set", settings.into()))
}

/// Sets the language the app speaks.
#[utoipa::path(
    put,
    path = "/settings/language",
    tag = "settings",
    request_body = SettingsLanguage,
    responses(
        (status = 200, description = "The settings, with the language set", body = SuccessEnvelope<Settings>),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the language is not offered",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn set_language(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<SettingsLanguage>,
) -> ApiResult<Settings> {
    let settings = use_cases
        .set_language
        .execute(body.into_input(principal.user_id)?)
        .await?;
    Ok(ApiSuccess::ok("Language set", settings.into()))
}

/// Sets the period over which Home shows the change of the person's capital.
#[utoipa::path(
    put,
    path = "/settings/home-period",
    tag = "settings",
    request_body = SettingsHomePeriod,
    responses(
        (status = 200, description = "The settings, with Home's period set", body = SuccessEnvelope<Settings>),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the period is not offered",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn set_home_period(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<SettingsHomePeriod>,
) -> ApiResult<Settings> {
    let settings = use_cases
        .set_home_period
        .execute(body.into_input(principal.user_id)?)
        .await?;
    Ok(ApiSuccess::ok("Home period set", settings.into()))
}

/// Sets the time zone the person's months are counted in.
///
/// The app sends the phone's. Past months are counted again in the new zone.
#[utoipa::path(
    put,
    path = "/settings/time-zone",
    tag = "settings",
    request_body = SettingsTimeZone,
    responses(
        (status = 200, description = "The settings, with the time zone set", body = SuccessEnvelope<Settings>),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the name is not in the shape of a time zone's, or no time zone has it",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn set_time_zone(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<SettingsTimeZone>,
) -> ApiResult<Settings> {
    let settings = use_cases
        .set_time_zone
        .execute(body.into_input(principal.user_id)?)
        .await
        .map_err(SettingsTimeZone::refused)?;
    Ok(ApiSuccess::ok("Time zone set", settings.into()))
}

/// Turns one kind of push notification on or off.
///
/// A kind the person never moved follows its default: on, but for `news`.
#[utoipa::path(
    put,
    path = "/settings/notifications",
    tag = "settings",
    request_body = SettingsNotification,
    responses(
        (status = 200, description = "The settings, with the switch set", body = SuccessEnvelope<Settings>),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the kind or its position is missing, or the kind is not one of the four",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn set_notification(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<SettingsNotification>,
) -> ApiResult<Settings> {
    let settings = use_cases
        .set_notification
        .execute(body.into_input(principal.user_id)?)
        .await?;
    Ok(ApiSuccess::ok("Notification set", settings.into()))
}

/// Records a tour of the app the person has seen.
///
/// Recording one again changes nothing.
#[utoipa::path(
    post,
    path = "/settings/tours-seen",
    tag = "settings",
    request_body = SettingsTourSeen,
    responses(
        (status = 200, description = "The tour is recorded", body = SuccessEnvelope<NoData>),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the tour is missing or not offered",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn mark_tour_seen(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<SettingsTourSeen>,
) -> ApiResult<NoData> {
    use_cases
        .mark_tour_seen
        .execute(body.into_input(principal.user_id)?)
        .await?;
    Ok(ApiSuccess::ok("Tour recorded", NoData))
}

/// Keeps the push token of the session that asks.
///
/// The app sends it at each start, once the phone allows notifications. A session has one token,
/// and a new one replaces it; a token another session held moves to this one, the same phone
/// signed in again. The answer never quotes the token.
#[utoipa::path(
    put,
    path = "/settings/push-token",
    tag = "settings",
    request_body = SettingsPushToken,
    responses(
        (status = 200, description = "The token is kept", body = SuccessEnvelope<NoData>),
        (
            status = 422,
            description = "`VALIDATION_FAILED`: the token is missing or not an Expo push token",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn keep_push_token(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<SettingsPushToken>,
) -> ApiResult<NoData> {
    use_cases
        .keep_push_token
        .execute(body.into_input(principal.user_id, principal.session_id)?)
        .await?;
    Ok(ApiSuccess::ok("Push token kept", NoData))
}

/// Removes the push token of the session that asks.
///
/// A session that holds no token answers the same.
#[utoipa::path(
    delete,
    path = "/settings/push-token",
    tag = "settings",
    responses(
        (status = 200, description = "The session holds no token", body = SuccessEnvelope<NoData>),
        (
            status = 503,
            description = "`SETTINGS_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn forget_push_token(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<NoData> {
    use_cases
        .forget_push_token
        .execute(ForgetPushTokenInput {
            user: principal.user_id,
            session: principal.session_id,
        })
        .await?;
    Ok(ApiSuccess::ok("Push token removed", NoData))
}

/// Every catalog the onboarding and the settings offer.
///
/// It comes from the code, so it reads no database and cannot be unavailable.
#[utoipa::path(
    get,
    path = "/options",
    tag = "settings",
    responses(
        (status = 200, description = "The catalogs", body = SuccessEnvelope<Options>),
    ),
)]
async fn list_options(State(use_cases): UseCases) -> ApiResult<Options> {
    Ok(ApiSuccess::ok(
        "Options read",
        use_cases.list_options.execute().into(),
    ))
}
