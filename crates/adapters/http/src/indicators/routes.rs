//! The routes of indicators: the official figures and the banks' rates (BAR-32 spec §3.13, §3.17,
//! §3.19; BAR-39 plan, task 5).

use std::sync::Arc;

use axum::extract::State;
use barras_indicators::application::{GetIndicators, ListBankRates, ListObservations};
use barras_indicators::domain::errors::IndicatorsError as E;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::dto::{BankRates, Indicators, ObservationPage, Observations};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::ValidatedQuery;
use crate::router::{Access, ApiRouter};

/// The use cases the routes of indicators call, which the composition root builds.
pub struct IndicatorsUseCases {
    pub get_indicators: GetIndicators,
    pub list_observations: ListObservations,
    pub list_bank_rates: ListBankRates,
}

type UseCases = State<Arc<IndicatorsUseCases>>;

/// The routes of indicators, over `use_cases`.
pub fn indicators_routes(use_cases: IndicatorsUseCases) -> ApiRouter {
    let read = Access::to(Permission::IndicatorsRead);
    ApiRouter::new()
        .route(routes!(get_indicators), read, &[E::UNAVAILABLE])
        .route(
            routes!(list_observations),
            read,
            &[
                ApiError::VALIDATION_FAILED,
                E::PLAN_REQUIRED,
                E::UNAVAILABLE,
            ],
        )
        .route(routes!(list_bank_rates), read, &[E::UNAVAILABLE])
        .with_state(Arc::new(use_cases))
}

/// The official figures of today.
///
/// Inflation and unemployment, each with its newest month and the one before, and the TRM of the
/// day. The same for every plan.
#[utoipa::path(
    get,
    path = "/indicators",
    tag = "indicators",
    responses(
        (status = 200, description = "The figures", body = SuccessEnvelope<Indicators>),
        (status = 503, description = "`INDICATORS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn get_indicators(State(use_cases): UseCases, Bearer(_): Bearer) -> ApiResult<Indicators> {
    let indicators = use_cases.get_indicators.execute().await?;
    Ok(ApiSuccess::ok("Indicators read", indicators.into()))
}

/// The months of an official figure, the newest first.
///
/// Every plan sees the 12 newest, and `more` says whether older ones exist; with the feature
/// `FULL_HISTORY` a page holds 50, and `nextCursor` reads the one after.
#[utoipa::path(
    get,
    path = "/indicators/observations",
    tag = "indicators",
    params(
        ("series" = String, Query, description = "The figure: `inflation` or `unemployment`"),
        ("cursor" = Option<String>, Query, description = "The `nextCursor` of the page before, as it was given, a month \
                       `YYYY-MM`; the first page when left out. It needs `FULL_HISTORY`"),
    ),
    responses(
        (status = 200, description = "The page", body = SuccessEnvelope<Observations>),
        (status = 403, description = "`PERMISSION_DENIED`: the token's role does not grant the permission this needs; or \
                       `PLAN_REQUIRED`: the token's plan does not include the months before a `cursor`", body = ErrorEnvelope),
        (status = 422, description = "`VALIDATION_FAILED`: `series` is missing or is not a figure's code, or `cursor` is not a \
                       month", body = ErrorEnvelope),
        (status = 503, description = "`INDICATORS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_observations(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedQuery(page): ValidatedQuery<ObservationPage>,
) -> ApiResult<Observations> {
    let input = page.into_input(principal.entitlements)?;
    let series = input.series;
    let observations = use_cases.list_observations.execute(input).await?;
    Ok(ApiSuccess::ok(
        "Observations read",
        Observations::of(series, observations),
    ))
}

/// What each bank pays for savings and for CDTs.
///
/// The rates each bank reported last to the Superintendencia Financiera, of its own day and at most
/// 30 days old. They inform, and recommend no bank. The same for every plan.
#[utoipa::path(
    get,
    path = "/bank-rates",
    tag = "indicators",
    responses(
        (status = 200, description = "The rates", body = SuccessEnvelope<BankRates>),
        (status = 503, description = "`INDICATORS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_bank_rates(State(use_cases): UseCases, Bearer(_): Bearer) -> ApiResult<BankRates> {
    let rates = use_cases.list_bank_rates.execute().await?;
    Ok(ApiSuccess::ok("Bank rates read", rates.into()))
}
