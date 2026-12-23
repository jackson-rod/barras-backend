//! The routes of markets: the catalog of instruments, its list and each instrument (BAR-33 plan
//! R5, R6, R11, S5, S9); and Mercados, the same with their prices (BAR-32 spec §3.8).

use std::sync::Arc;

use axum::extract::State;
use barras_kernel::{InstrumentId, PageLimit, Permission};
use barras_markets::application::{
    GetBars, GetBarsInput, GetInstrument, GetMarket, ListInstruments, ListMarkets, ListPopular,
};
use barras_markets::domain::errors::MarketsError as E;
use utoipa_axum::routes;

use super::dto::{
    BarsQuery, Instrument, InstrumentPage, Instruments, MarketBars, MarketPage, Markets,
    PopularMarkets,
};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedQuery};
use crate::router::{Access, ApiRouter};

/// The use cases the routes of markets call, which the composition root builds.
pub struct MarketsUseCases {
    pub list_instruments: ListInstruments,
    pub get_instrument: GetInstrument,
    pub list_markets: ListMarkets,
    pub list_popular: ListPopular,
    pub get_market: GetMarket,
    pub get_bars: GetBars,
}

type UseCases = State<Arc<MarketsUseCases>>;

/// The routes of markets, over `use_cases`.
pub fn markets_routes(use_cases: MarketsUseCases) -> ApiRouter {
    let read = || Access::to(Permission::MarketsRead);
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

/// An instrument's page.
///
/// The instrument and its latest quote, with whom its prices are owed to. A delisted instrument
/// keeps its page, with `delistedAt`.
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
    _: Bearer,
    PathIds([id]): PathIds<1>,
) -> ApiResult<MarketPage> {
    let market = use_cases
        .get_market
        .execute(InstrumentId::from_uuid(id))
        .await?;
    Ok(ApiSuccess::ok("Market read", market.into()))
}

/// An instrument's chart.
///
/// Every bar that starts within the range, back from now, the oldest first, in one answer. A
/// delisted instrument keeps its chart. Every plan sees `day` and `week`; `month` and `year` need
/// the feature `FULL_HISTORY`.
#[utoipa::path(
    get,
    path = "/markets/{instrumentId}/bars",
    tag = "markets",
    params(
        ("instrumentId" = String, Path, format = "uuid", description = "The instrument's id"),
        ("range" = String, Query, description = "`day`, the last 24 hours by minutes; `week`, 7 days by hours; `month`, 30 \
                       days by hours; or `year`, 366 days by days of Bogotá"),
    ),
    responses(
        (status = 200, description = "The chart", body = SuccessEnvelope<MarketBars>),
        (status = 403, description = "`PERMISSION_DENIED`: the token's role does not grant the permission this needs; or \
                       `PLAN_REQUIRED`: the token's plan does not include `month` nor `year`, whether or not the \
                       instrument exists", body = ErrorEnvelope),
        (status = 404, description = "`INSTRUMENT_NOT_FOUND`: no instrument, listed or delisted, has that id", body = ErrorEnvelope),
        (status = 422, description = "`VALIDATION_FAILED`: `range` is missing, or is none of the four", body = ErrorEnvelope),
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
        range: query.into_range()?,
        entitlements: principal.entitlements,
    };
    let series = use_cases.get_bars.execute(input).await?;
    Ok(ApiSuccess::ok("Bars read", series.into()))
}
