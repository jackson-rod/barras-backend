//! The routes of what a person on Pro follows: their lists of instruments and their price alerts
//! (BAR-53 spec §3.10, §3.11; BAR-57 plan R1 to R5). What makes or changes one
//! needs `STOCK_TRACKER`. The reads and the deletions do not: whoever loses Pro keeps the records, which
//! are their data, and finds them as they were on coming back.

use std::sync::Arc;

use axum::extract::State;
use barras_kernel::{Feature, Permission};
use barras_markets::application::{
    CreatePriceAlert, CreateWatchlist, DeletePriceAlert, DeleteWatchlist, EditPriceAlert,
    EditWatchlist, ListPriceAlerts, ListWatchlists,
};
use barras_markets::domain::errors::MarketsError as E;
use barras_markets::domain::price_alert::PriceAlertId;
use barras_markets::domain::watchlist::WatchlistId;
use utoipa_axum::routes;

use super::dto::{
    NewPriceAlert, NewWatchlist, PriceAlert, PriceAlertUpdate, PriceAlerts, Watchlist,
    WatchlistUpdate, Watchlists,
};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedJson};
use crate::made;
use crate::router::{Access, ApiRouter};

/// The use cases the routes of the lists and the price alerts call, which the composition root
/// builds.
pub struct TrackerUseCases {
    pub list_watchlists: ListWatchlists,
    pub create_watchlist: CreateWatchlist,
    pub edit_watchlist: EditWatchlist,
    pub delete_watchlist: DeleteWatchlist,
    pub list_price_alerts: ListPriceAlerts,
    pub create_price_alert: CreatePriceAlert,
    pub edit_price_alert: EditPriceAlert,
    pub delete_price_alert: DeletePriceAlert,
}

type UseCases = State<Arc<TrackerUseCases>>;

/// The routes of the lists and the price alerts, over `use_cases`.
pub fn tracker_routes(use_cases: TrackerUseCases) -> ApiRouter {
    let read = || Access::to(Permission::MarketsRead);
    let write = || Access::to_with_feature(Permission::MarketsWrite, Feature::StockTracker);
    let delete = || Access::to(Permission::MarketsWrite);
    ApiRouter::new()
        .route(routes!(list_watchlists), read(), &[E::UNAVAILABLE])
        .route(
            routes!(create_watchlist),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::INSTRUMENT_NOT_FOUND,
                E::WATCHLIST_LIMIT_REACHED,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(edit_watchlist),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::WATCHLIST_NOT_FOUND,
                E::INSTRUMENT_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(delete_watchlist),
            delete(),
            &[E::WATCHLIST_NOT_FOUND, E::UNAVAILABLE],
        )
        .route(routes!(list_price_alerts), read(), &[E::UNAVAILABLE])
        .route(
            routes!(create_price_alert),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::INSTRUMENT_NOT_FOUND,
                E::ALERT_NOT_AVAILABLE,
                E::ALERT_ALREADY_REACHED,
                E::ALERT_LIMIT_REACHED,
                E::RECORD_ID_TAKEN,
                E::RECORD_DELETED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(edit_price_alert),
            write(),
            &[
                ApiError::VALIDATION_FAILED,
                E::ALERT_NOT_FOUND,
                E::ALERT_NOT_AVAILABLE,
                E::ALERT_ALREADY_REACHED,
                E::ALERT_LIMIT_REACHED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(delete_price_alert),
            delete(),
            &[E::ALERT_NOT_FOUND, E::UNAVAILABLE],
        )
        .with_state(Arc::new(use_cases))
}

/// The field that holds the id the module refuses for its age.
fn refused_id(error: &E) -> &'static [&'static str] {
    match error {
        E::RecordIdNotValid => &["id"],
        _ => &[],
    }
}

/// The person's lists, with the prices of what they hold.
///
/// Every list in one answer, 10 at most and so with no cursor, in the order they were made; each
/// names its instruments by id, and `instruments` holds each of them once, in the shape of Mercados'
/// list. A delisted one stays, with `delistedAt`, until the person takes it out.
/// Without Pro a person still reads and deletes their lists, and neither makes nor changes one.
#[utoipa::path(
    get,
    path = "/watchlists",
    tag = "markets",
    responses(
        (status = 200, description = "The lists", body = SuccessEnvelope<Watchlists>),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_watchlists(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Watchlists> {
    let lists = use_cases.list_watchlists.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Lists read", lists.into()))
}

/// Makes a list of instruments.
///
/// One sent again under its `id` is made once: when no answer came, or a 503 did, send the same body
/// again. A person has at most 10 lists, each of at most 50 instruments; two may have the same name.
#[utoipa::path(
    post,
    path = "/watchlists",
    tag = "markets",
    request_body = NewWatchlist,
    responses(
        (status = 200, description = "An earlier try had made it: the list as it is now, and nothing changed", body = SuccessEnvelope<Watchlist>),
        (status = 201, description = "The list made", body = SuccessEnvelope<Watchlist>),
        (status = 404, description = "`INSTRUMENT_NOT_FOUND`: an instrument named does not exist", body = ErrorEnvelope),
        (status = 409, description = "`WATCHLIST_LIMIT_REACHED`: the person has 10 lists, or deleted too many records of \
                       late; `RECORD_ID_TAKEN`: the `id` is of another record; `RECORD_DELETED`: the \
                       person deleted the record of that `id`", body = ErrorEnvelope),
        (status = 422, description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, more than 50 \
                       instruments or one twice included, or a new `id` was made over 90 days ago or \
                       over a day ahead", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn create_watchlist(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewWatchlist>,
) -> ApiResult<Watchlist> {
    let input = body.into_input(principal.user_id)?;
    let made = use_cases.create_watchlist.execute(input).await;
    made::answer(made, "List created", refused_id)
}

/// Changes a list whole: its name, its instruments and their order.
#[utoipa::path(
    put,
    path = "/watchlists/{watchlistId}",
    tag = "markets",
    params(("watchlistId" = String, Path, format = "uuid", description = "The list's id")),
    request_body = WatchlistUpdate,
    responses(
        (status = 200, description = "The list as it is now", body = SuccessEnvelope<Watchlist>),
        (status = 404, description = "`WATCHLIST_NOT_FOUND`: the person has no list of that id; \
                       `INSTRUMENT_NOT_FOUND`: an instrument named does not exist", body = ErrorEnvelope),
        (status = 422, description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, more than 50 \
                       instruments or one twice included", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn edit_watchlist(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<WatchlistUpdate>,
) -> ApiResult<Watchlist> {
    let input = body.into_input(principal.user_id, WatchlistId::from_uuid(id))?;
    let list = use_cases.edit_watchlist.execute(input).await?;
    Ok(ApiSuccess::ok("List changed", list.into()))
}

/// Deletes a list.
///
/// Its `id` stays spent: a try to make it that arrives late answers `RECORD_DELETED`.
#[utoipa::path(
    delete,
    path = "/watchlists/{watchlistId}",
    tag = "markets",
    params(("watchlistId" = String, Path, format = "uuid", description = "The list's id")),
    responses(
        (status = 200, description = "The list is deleted", body = SuccessEnvelope<NoData>),
        (status = 404, description = "`WATCHLIST_NOT_FOUND`: the person has no list of that id", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn delete_watchlist(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    use_cases
        .delete_watchlist
        .execute(principal.user_id, WatchlistId::from_uuid(id))
        .await?;
    Ok(ApiSuccess::ok("List deleted", NoData))
}

/// The person's price alerts.
///
/// Those that wait and those that fired, in one answer, 200 at most and so with no cursor, the newest
/// made first. Without Pro a person still reads and deletes their alerts, but one that waits tells
/// nobody until they are on Pro again.
#[utoipa::path(
    get,
    path = "/price-alerts",
    tag = "markets",
    responses(
        (status = 200, description = "The alerts", body = SuccessEnvelope<PriceAlerts>),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_price_alerts(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<PriceAlerts> {
    let alerts = use_cases
        .list_price_alerts
        .execute(principal.user_id)
        .await?;
    Ok(ApiSuccess::ok("Alerts read", alerts.into()))
}

/// Asks to be told when an instrument reaches a price.
///
/// The server says from the instrument's quote whether it must rise or fall to the price. One sent
/// again under its `id` is made once: when no answer came, or a 503 did, send the same body again. A
/// person has at most 50 alerts waiting, and keeps at most 200 in all.
#[utoipa::path(
    post,
    path = "/price-alerts",
    tag = "markets",
    request_body = NewPriceAlert,
    responses(
        (status = 200, description = "An earlier try had made it: the alert as it is now, and nothing changed", body = SuccessEnvelope<PriceAlert>),
        (status = 201, description = "The alert made, which waits", body = SuccessEnvelope<PriceAlert>),
        (status = 404, description = "`INSTRUMENT_NOT_FOUND`: no instrument has that id", body = ErrorEnvelope),
        (status = 409, description = "`ALERT_NOT_AVAILABLE`: the instrument has no live price, as a stock or a \
                       delisted one; `ALERT_ALREADY_REACHED`: the instrument is at that price now; \
                       `ALERT_LIMIT_REACHED`: the person has 50 alerts waiting, or 200 in all, or \
                       deleted too many records of late; `RECORD_ID_TAKEN`: the `id` is of another \
                       record; `RECORD_DELETED`: the person deleted the record of that `id`", body = ErrorEnvelope),
        (status = 422, description = "`VALIDATION_FAILED`: a field is missing or breaks its rule, or a new `id` was \
                       made over 90 days ago or over a day ahead", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later, as when the instrument has no quote of \
                       the last 15 minutes", body = ErrorEnvelope),
    ),
)]
async fn create_price_alert(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedJson(body): ValidatedJson<NewPriceAlert>,
) -> ApiResult<PriceAlert> {
    let input = body.into_input(principal.user_id)?;
    let made = use_cases.create_price_alert.execute(input).await;
    made::answer(made, "Alert created", refused_id)
}

/// Gives an alert a price, the one it had or another, and turns it on again.
///
/// The price is judged as a new alert's, by the quote of now, and the alert waits from this moment,
/// whether it waited before or had fired.
#[utoipa::path(
    put,
    path = "/price-alerts/{alertId}",
    tag = "markets",
    params(("alertId" = String, Path, format = "uuid", description = "The alert's id")),
    request_body = PriceAlertUpdate,
    responses(
        (status = 200, description = "The alert, which waits", body = SuccessEnvelope<PriceAlert>),
        (status = 404, description = "`ALERT_NOT_FOUND`: the person has no alert of that id", body = ErrorEnvelope),
        (status = 409, description = "`ALERT_NOT_AVAILABLE`: the instrument has no live price any more; \
                       `ALERT_ALREADY_REACHED`: the instrument is at that price now; \
                       `ALERT_LIMIT_REACHED`: 50 other alerts of the person's wait", body = ErrorEnvelope),
        (status = 422, description = "`VALIDATION_FAILED`: `price` is missing or is not a price", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later, as when the instrument has no quote of \
                       the last 15 minutes", body = ErrorEnvelope),
    ),
)]
async fn edit_price_alert(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedJson(body): ValidatedJson<PriceAlertUpdate>,
) -> ApiResult<PriceAlert> {
    let input = body.into_input(principal.user_id, PriceAlertId::from_uuid(id))?;
    let alert = use_cases.edit_price_alert.execute(input).await?;
    Ok(ApiSuccess::ok("Alert turned on", alert.into()))
}

/// Deletes an alert, whether it waits or fired.
///
/// Its `id` stays spent: a try to make it that arrives late answers `RECORD_DELETED`.
#[utoipa::path(
    delete,
    path = "/price-alerts/{alertId}",
    tag = "markets",
    params(("alertId" = String, Path, format = "uuid", description = "The alert's id")),
    responses(
        (status = 200, description = "The alert is deleted", body = SuccessEnvelope<NoData>),
        (status = 404, description = "`ALERT_NOT_FOUND`: the person has no alert of that id", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn delete_price_alert(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    use_cases
        .delete_price_alert
        .execute(principal.user_id, PriceAlertId::from_uuid(id))
        .await?;
    Ok(ApiSuccess::ok("Alert deleted", NoData))
}
