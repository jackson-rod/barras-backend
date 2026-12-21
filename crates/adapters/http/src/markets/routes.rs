//! The routes of markets: the catalog of instruments, its list and each instrument (BAR-33 plan
//! R5, R6, R11, S5, S9).

use std::sync::Arc;

use axum::extract::State;
use barras_kernel::{InstrumentId, Permission};
use barras_markets::application::{GetInstrument, ListInstruments};
use barras_markets::domain::errors::MarketsError as E;
use utoipa_axum::routes;

use super::dto::{Instrument, InstrumentPage, Instruments};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::{PathIds, ValidatedQuery};
use crate::router::{Access, ApiRouter};

/// The use cases the routes of markets call, which the composition root builds.
pub struct MarketsUseCases {
    pub list_instruments: ListInstruments,
    pub get_instrument: GetInstrument,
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
        (status = 422, description = "`VALIDATION_FAILED`: `limit` is not 1 to 50, `after` is not an \
                       instrument's id, `class` is neither `crypto` nor `stocks`, or `q` breaks its rule", body = ErrorEnvelope),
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
        .execute(page.into_input()?)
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
