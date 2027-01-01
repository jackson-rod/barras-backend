//! The routes of markets: the catalog of instruments, its list and each instrument (BAR-33 plan
//! R5, R6, R11, S5, S9); and Mercados, the same with their prices (BAR-32 spec §3.8),
//! the person's favourites (§3.12), and the trends (§3.11), with an instrument's history of them (BAR-56
//! plan R7).

use std::sync::Arc;

use axum::extract::State;
use barras_kernel::{Feature, InstrumentId, PageLimit, Permission};
use barras_markets::application::{
    GetBars, GetBarsInput, GetInstrument, GetMarket, GetTrendHistory, ListFavorites,
    ListInstruments, ListMarkets, ListPopular, ListTrends, StarInstrument, UnstarInstrument,
};
use barras_markets::domain::errors::MarketsError as E;
use utoipa_axum::routes;

use super::dto::{
    BarsQuery, Favorites, Instrument, InstrumentPage, Instruments, MarketBars, MarketPage, Markets,
    PopularMarkets, TrendHistory, TrendHistoryQuery, Trends,
};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedQuery};
use crate::router::{Access, ApiRouter};

/// The use cases the routes of markets call, which the composition root builds.
pub struct MarketsUseCases {
    pub list_instruments: ListInstruments,
    pub get_instrument: GetInstrument,
    pub list_markets: ListMarkets,
    pub list_popular: ListPopular,
    pub list_trends: ListTrends,
    pub get_trend_history: GetTrendHistory,
    pub get_market: GetMarket,
    pub get_bars: GetBars,
    pub list_favorites: ListFavorites,
    pub star_instrument: StarInstrument,
    pub unstar_instrument: UnstarInstrument,
}

type UseCases = State<Arc<MarketsUseCases>>;

/// The routes of markets, over `use_cases`.
pub fn markets_routes(use_cases: MarketsUseCases) -> ApiRouter {
    let read = || Access::to(Permission::MarketsRead);
    let write = || Access::to(Permission::MarketsWrite);
    ApiRouter::new()
        .route(
            routes!(list_instruments),
            read(),
            &[ApiError::VALIDATION_FAILED, E::UNAVAILABLE],
        )
        .route(
            routes!(get_instrument),
            read(),
            &[E::INSTRUMENT_NOT_FOUND, E::UNAVAILABLE],
        )
        .route(
            routes!(list_markets),
            read(),
            &[ApiError::VALIDATION_FAILED, E::UNAVAILABLE],
        )
        .route(routes!(list_popular), read(), &[E::UNAVAILABLE])
        .route(routes!(list_trends), read(), &[E::UNAVAILABLE])
        .route(
            routes!(get_market),
            read(),
            &[E::INSTRUMENT_NOT_FOUND, E::UNAVAILABLE],
        )
        .route(
            routes!(get_bars),
            read(),
            &[
                ApiError::VALIDATION_FAILED,
                E::INSTRUMENT_NOT_FOUND,
                E::PLAN_REQUIRED,
                E::UNAVAILABLE,
            ],
        )
        .route(
            routes!(get_trend_history),
            Access::to_with_feature(Permission::MarketsRead, Feature::FullHistory),
            &[
                ApiError::VALIDATION_FAILED,
                E::INSTRUMENT_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(routes!(list_favorites), read(), &[E::UNAVAILABLE])
        .route(
            routes!(star_instrument),
            write(),
            &[
                E::FAVORITE_LIMIT_REACHED,
                E::INSTRUMENT_NOT_FOUND,
                E::UNAVAILABLE,
            ],
        )
        .route(routes!(unstar_instrument), write(), &[E::UNAVAILABLE])
        .with_state(Arc::new(use_cases))
}

/// The catalog's instruments, by name.
///
/// A page holds the instruments listed now, by name, then by id; `next` reads the one after.
/// `class` keeps one class, and `q` the instruments whose name or symbol holds the text, in any
/// case.
#[utoipa::path(
    get,
    path = "/instruments",
    tag = "markets",
    params(
        ("limit" = Option<u32>, Query, minimum = 1, maximum = 50, description = "How many instruments at most, 20 when left out"),
        ("after" = Option<String>, Query, format = "uuid", description = "The `next` of the page before, as it was given; the first \
                       page when left out. An id no instrument has gives an empty page"),
        ("class" = Option<String>, Query, description = "`crypto` or `stocks`: the instruments of that class alone; every \
                       class when left out"),
        ("q" = Option<String>, Query, description = "Text to find in an instrument's name or symbol, in any case: 1 to \
                   64 characters once trimmed, none of them a control character"),
    ),
    responses(
        (status = 200, description = "The page", body = SuccessEnvelope<Instruments>),
        (status = 422, description = "`VALIDATION_FAILED`: `limit` is not 1 to 50, `after` is not a \
                       canonical UUID, `class` is neither `crypto` nor `stocks`, or `q` breaks its rule", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_instruments(
    State(use_cases): UseCases,
    _: Bearer,
    ValidatedQuery(page): ValidatedQuery<InstrumentPage>,
) -> ApiResult<Instruments> {
    let instruments = use_cases
        .list_instruments
        .execute(page.into_input(PageLimit::DEFAULT)?)
        .await?;
    Ok(ApiSuccess::ok("Instruments read", instruments.into()))
}

/// An instrument of the catalog.
#[utoipa::path(
    get,
    path = "/instruments/{instrumentId}",
    tag = "markets",
    params(("instrumentId" = String, Path, format = "uuid", description = "The instrument's id")),
    responses(
        (status = 200, description = "The instrument", body = SuccessEnvelope<Instrument>),
        (status = 404, description = "`INSTRUMENT_NOT_FOUND`: no instrument listed now has that id", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn get_instrument(
    State(use_cases): UseCases,
    _: Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<Instrument> {
    let instrument = use_cases
        .get_instrument
        .execute(InstrumentId::from_uuid(id))
        .await?;
    Ok(ApiSuccess::ok("Instrument read", instrument.into()))
}

/// How many instruments a page of Mercados holds when the request names no limit.
const MARKETS_PAGE: PageLimit = PageLimit::LARGEST;

/// The listed instruments with their prices, by name.
///
/// Mercados' list: each instrument has its latest quote and a sparkline of its last 24 hours. A
/// page holds the instruments listed now, by name, then by id; `next` reads the one after. `class`
/// keeps one class, and `q` the instruments whose name or symbol holds the text, in any case.
#[utoipa::path(
    get,
    path = "/markets",
    tag = "markets",
    params(
        ("limit" = Option<u32>, Query, minimum = 1, maximum = 50, description = "How many instruments at most, 50 when left out"),
        ("after" = Option<String>, Query, format = "uuid", description = "The `next` of the page before, as it was given; the first \
                       page when left out. An id no instrument has gives an empty page"),
        ("class" = Option<String>, Query, description = "`crypto` or `stocks`: the instruments of that class alone; every \
                       class when left out"),
        ("q" = Option<String>, Query, description = "Text to find in an instrument's name or symbol, in any case: 1 to \
                   64 characters once trimmed, none of them a control character"),
    ),
    responses(
        (status = 200, description = "The page", body = SuccessEnvelope<Markets>),
        (status = 422, description = "`VALIDATION_FAILED`: `limit` is not 1 to 50, `after` is not a \
                       canonical UUID, `class` is neither `crypto` nor `stocks`, or `q` breaks its rule", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_markets(
    State(use_cases): UseCases,
    _: Bearer,
    ValidatedQuery(page): ValidatedQuery<InstrumentPage>,
) -> ApiResult<Markets> {
    let input = page.into_input(MARKETS_PAGE)?;
    let markets = use_cases.list_markets.execute(input).await?;
    Ok(ApiSuccess::ok("Markets read", markets.into()))
}

/// The 10 most traded cryptos.
///
/// Those of most quote volume over the last 24 hours, the most first, the same for everyone. One
/// whose quote is 7 days old or more is left out, so there may be fewer than 10.
#[utoipa::path(
    get,
    path = "/markets/popular",
    tag = "markets",
    responses(
        (status = 200, description = "The most traded", body = SuccessEnvelope<PopularMarkets>),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_popular(State(use_cases): UseCases, _: Bearer) -> ApiResult<PopularMarkets> {
    let popular = use_cases.list_popular.execute().await?;
    Ok(ApiSuccess::ok("Popular markets read", popular.into()))
}

/// The trends.
///
/// The instruments ranked by how much is happening to them over 24 hours, by their move, their
/// volume and their news, every minute. The list is the same for everyone and informative only:
/// `disclaimer` says so on every answer. Every plan sees the 8 first, and one with the feature
/// `ALL_SUGGESTIONS` 50 at most, so with no cursor; `more` says whether others are ranked. A ranking 24 hours
/// old or older is not shown: the list is empty.
#[utoipa::path(
    get,
    path = "/trends",
    tag = "markets",
    responses(
        (status = 200, description = "The trends", body = SuccessEnvelope<Trends>),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_trends(State(use_cases): UseCases, Bearer(principal): Bearer) -> ApiResult<Trends> {
    let trends = use_cases
        .list_trends
        .execute(principal.entitlements)
        .await?;
    Ok(ApiSuccess::ok("Trends read", trends.into()))
}

/// An instrument's page.
///
/// The instrument, its latest quote, its place in the trends and its 3 newest headlines, with whom
/// they are owed to, and whether the person starred it. A delisted instrument keeps its page, with
/// `delistedAt`. `trend` is `null` when the instrument is not ranked, or is ranked past what the
/// plan shows of the trends: the 8 first, and with the feature `ALL_SUGGESTIONS` every one.
#[utoipa::path(
    get,
    path = "/markets/{instrumentId}",
    tag = "markets",
    params(("instrumentId" = String, Path, format = "uuid", description = "The instrument's id")),
    responses(
        (status = 200, description = "The page", body = SuccessEnvelope<MarketPage>),
        (status = 404, description = "`INSTRUMENT_NOT_FOUND`: no instrument, listed or delisted, has that id", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn get_market(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<MarketPage> {
    let market = use_cases
        .get_market
        .execute(
            principal.user_id,
            InstrumentId::from_uuid(id),
            principal.entitlements,
        )
        .await?;
    Ok(ApiSuccess::ok("Market read", market.into()))
}

/// An instrument's chart.
///
/// Every bar that starts within the range, back from now, the oldest first, in one answer. A
/// delisted instrument keeps its chart. Every plan sees `day`, `week` and `month`; `year`, `all` and
/// `before` need the feature `FULL_HISTORY`. `interval` says how long each bar lasts: that of `all`
/// goes from days to weeks once the instrument has more than 1,000 days.
#[utoipa::path(
    get,
    path = "/markets/{instrumentId}/bars",
    tag = "markets",
    params(
        ("instrumentId" = String, Path, format = "uuid", description = "The instrument's id"),
        ("range" = String, Query, description = "`day`, the last 24 hours by minutes; `week`, 7 days by hours; `month`, 30 \
                       days by hours; `year`, 366 days by days of Bogotá; or `all`, every day there is, by days of \
                       Bogotá up to 1,000 and by weeks from Monday past them"),
        ("before" = Option<String>, Query, format = "date", description = "A day of Bogotá, with `month` alone: the hours of \
                       the 30 days that end where it starts, in place of the last 30. Up to tomorrow, and at most 2 \
                       years back, as far as the hours are kept"),
    ),
    responses(
        (status = 200, description = "The chart", body = SuccessEnvelope<MarketBars>),
        (status = 403, description = "`PERMISSION_DENIED`: the token's role does not grant the permission this needs; or \
                       `PLAN_REQUIRED`: the token's plan does not include `year`, `all` nor `before`, whether or not \
                       the instrument exists", body = ErrorEnvelope),
        (status = 404, description = "`INSTRUMENT_NOT_FOUND`: no instrument, listed or delisted, has that id", body = ErrorEnvelope),
        (status = 422, description = "`VALIDATION_FAILED`: `range` is missing, or is none of the five; or `before` is no date as \
                       `2026-12-25`, comes with another range than `month`, or is after tomorrow or over 2 years back", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn get_bars(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedQuery(query): ValidatedQuery<BarsQuery>,
) -> ApiResult<MarketBars> {
    let input = GetBarsInput {
        instrument: InstrumentId::from_uuid(id),
        chart: query.into_chart()?,
        entitlements: principal.entitlements,
    };
    match use_cases.get_bars.execute(input).await {
        Ok(series) => Ok(ApiSuccess::ok("Bars read", series.into())),
        Err(E::ChartDateNotValid) => Err(BarsQuery::before_not_valid()),
        Err(error) => Err(error.into()),
    }
}

/// An instrument's history in the trends.
///
/// Where it was in the ranking, the oldest first, in one answer: a point an hour for `week` and
/// `month`, and one a day of Bogotá for `year`, which is the day's best place. An hour or a day in
/// which it was not ranked has no point. A delisted instrument keeps its history. It is informative
/// only: `disclaimer` says so on every answer.
#[utoipa::path(
    get,
    path = "/markets/{instrumentId}/trend-history",
    tag = "markets",
    params(
        ("instrumentId" = String, Path, format = "uuid", description = "The instrument's id"),
        ("range" = String, Query, description = "`week`, the last 7 days by hours; `month`, 30 days by hours; or `year`, \
                       366 days by days of Bogotá"),
    ),
    responses(
        (status = 200, description = "The history", body = SuccessEnvelope<TrendHistory>),
        (status = 404, description = "`INSTRUMENT_NOT_FOUND`: no instrument, listed or delisted, has that id", body = ErrorEnvelope),
        (status = 422, description = "`VALIDATION_FAILED`: `range` is missing, or is none of the three", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn get_trend_history(
    State(use_cases): UseCases,
    _: Bearer,
    PathIds([id]): PathIds<1>,
    ValidatedQuery(query): ValidatedQuery<TrendHistoryQuery>,
) -> ApiResult<TrendHistory> {
    let history = use_cases
        .get_trend_history
        .execute(InstrumentId::from_uuid(id), query.into_range()?)
        .await?;
    Ok(ApiSuccess::ok("Trend history read", history.into()))
}

/// The person's favourites.
///
/// The instruments they starred with their prices, in the shape of Mercados' list, the newest star
/// first, 50 at most and so with no cursor. A delisted one stays, with `delistedAt`, until its star
/// is removed.
#[utoipa::path(
    get,
    path = "/me/favorites",
    tag = "markets",
    responses(
        (status = 200, description = "The favourites", body = SuccessEnvelope<Favorites>),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_favorites(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
) -> ApiResult<Favorites> {
    let favorites = use_cases.list_favorites.execute(principal.user_id).await?;
    Ok(ApiSuccess::ok("Favorites read", favorites.into()))
}

/// Star an instrument.
///
/// It joins the person's favourites as the newest. One starred already stays as it is, at the limit
/// and delisted too, and answers the same.
#[utoipa::path(
    put,
    path = "/me/favorites/{instrumentId}",
    tag = "markets",
    params(("instrumentId" = String, Path, format = "uuid", description = "The instrument's id")),
    responses(
        (status = 200, description = "The instrument is starred", body = SuccessEnvelope<NoData>),
        (status = 404, description = "`INSTRUMENT_NOT_FOUND`: no instrument listed now has that id", body = ErrorEnvelope),
        (status = 409, description = "`FAVORITE_LIMIT_REACHED`: the person starred 50 instruments, the most a \
                       person may", body = ErrorEnvelope),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn star_instrument(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    use_cases
        .star_instrument
        .execute(principal.user_id, InstrumentId::from_uuid(id))
        .await?;
    Ok(ApiSuccess::ok("Instrument starred", NoData))
}

/// Remove an instrument's star.
///
/// It leaves the person's favourites. One not starred, or an id no instrument has, changes nothing
/// and answers the same.
#[utoipa::path(
    delete,
    path = "/me/favorites/{instrumentId}",
    tag = "markets",
    params(("instrumentId" = String, Path, format = "uuid", description = "The instrument's id")),
    responses(
        (status = 200, description = "The instrument is not starred", body = SuccessEnvelope<NoData>),
        (status = 503, description = "`MARKETS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn unstar_instrument(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<NoData> {
    use_cases
        .unstar_instrument
        .execute(principal.user_id, InstrumentId::from_uuid(id))
        .await?;
    Ok(ApiSuccess::ok("Instrument unstarred", NoData))
}
