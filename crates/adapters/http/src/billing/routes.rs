//! The routes of billing, over the module's use cases (BAR-53 spec §3.17; BAR-54 plan).

use std::sync::Arc;

use axum::extract::State;
use barras_billing::application::{GetCustomer, GetSubscription, SyncSubscription};
use barras_billing::domain::errors::BillingError as E;
use barras_kernel::Permission;
use utoipa_axum::routes;

use super::dto::{Subscription, SubscriptionCustomer};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, SuccessEnvelope};
use crate::router::{Access, ApiRouter};

/// The use cases the routes of billing call, which the composition root builds.
pub struct BillingUseCases {
    pub get_subscription: GetSubscription,
    pub get_customer: GetCustomer,
    pub sync: SyncSubscription,
}

type UseCases = State<Arc<BillingUseCases>>;

/// The routes of billing, over `use_cases`. A subscription is the person's account's, so they take
/// its permissions.
pub fn billing_routes(use_cases: BillingUseCases) -> ApiRouter {
    let read = Access::to(Permission::AccountRead);
    let write = || Access::to(Permission::AccountWrite);
    ApiRouter::new()
        .route(routes!(get_subscription), read, &[E::UNAVAILABLE])
        .route(routes!(get_customer), write(), &[E::UNAVAILABLE])
        // Its own `RATE_LIMITED` has the code every signed-in route lists.
        .route(routes!(sync_subscription), write(), &[E::UNAVAILABLE])
        .with_state(Arc::new(use_cases))
}

/// Reads the plan and the subscription it comes from.
#[utoipa::path(
    get,
    path = "/subscription",
    tag = "billing",
    responses(
        (status = 200, description = "The plan and the subscription", body = SuccessEnvelope<Subscription>),
        (
            status = 503,
            description = "`BILLING_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_subscription(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Subscription> {
    let summary = use_cases
        .get_subscription
        .execute(principal.user_id)
        .await?;
    Ok(ApiSuccess::ok("Subscription read", summary.into()))
}

/// Answers the id with which the app sets up RevenueCat, made the first time.
///
/// The app asks for it after signing in, before it shows a price. It is always the same.
#[utoipa::path(
    post,
    path = "/subscription/customer",
    tag = "billing",
    responses(
        (status = 200, description = "The id for RevenueCat", body = SuccessEnvelope<SubscriptionCustomer>),
        (
            status = 503,
            description = "`BILLING_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn get_customer(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<SubscriptionCustomer> {
    let customer = use_cases.get_customer.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Customer read", customer.into()))
}

/// Reads the subscription again from the store, after a purchase or a restore, and answers it.
///
/// The app then refreshes its session, whose access token carries the plan.
#[utoipa::path(
    post,
    path = "/subscription/sync",
    tag = "billing",
    responses(
        (status = 200, description = "The plan and the subscription, just read", body = SuccessEnvelope<Subscription>),
        (
            status = 429,
            description = "`RATE_LIMITED`: past 20 in an hour, or past what a person may ask at once; `Retry-After` says when to try again",
            body = ErrorEnvelope,
        ),
        (
            status = 503,
            description = "`BILLING_UNAVAILABLE`: try again later",
            body = ErrorEnvelope,
        ),
    ),
)]
async fn sync_subscription(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Subscription> {
    let summary = use_cases.sync.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Subscription read again", summary.into()))
}
