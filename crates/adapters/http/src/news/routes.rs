//! The route of news: the headlines (BAR-32 spec §3.10, §3.17, §3.19; BAR-37 plan R8).

use std::sync::Arc;

use axum::extract::State;
use barras_kernel::Permission;
use barras_news::application::ListHeadlines;
use barras_news::domain::errors::NewsError as E;
use utoipa_axum::routes;

use super::dto::{HeadlinePage, Headlines};
use crate::auth::SignedIn as Bearer;
use crate::envelope::{ApiResult, ApiSuccess, ErrorEnvelope, SuccessEnvelope};
use crate::error::ApiError;
use crate::extract::ValidatedQuery;
use crate::router::{Access, ApiRouter};

/// The use case the route of news calls, which the composition root builds.
pub struct NewsUseCases {
    pub list_headlines: ListHeadlines,
}

type UseCases = State<Arc<NewsUseCases>>;

/// The route of news, over `use_cases`.
pub fn news_routes(use_cases: NewsUseCases) -> ApiRouter {
    ApiRouter::new()
        .route(
            routes!(list_headlines),
            Access::to(Permission::NewsRead),
            &[
                ApiError::VALIDATION_FAILED,
                E::PLAN_REQUIRED,
                E::UNAVAILABLE,
            ],
        )
        .with_state(Arc::new(use_cases))
}

/// The headlines, the newest first.
///
/// Of every instrument and of none, or of one alone. Each is a title and the link of its article,
/// never the article's text. Every plan sees the 8 newest, and `more` says whether older ones
/// exist; with the feature `ALL_NEWS` a page holds 50, and `nextCursor` reads the one after.
#[utoipa::path(
    get,
    path = "/news",
    tag = "news",
    params(
        ("instrumentId" = Option<String>, Query, format = "uuid", description = "The headlines that name this instrument alone; every \
                       one when left out. An id no instrument has gives an empty page"),
        ("cursor" = Option<String>, Query, format = "uuid", description = "The `nextCursor` of the page before, as it was given; the \
                       first page when left out. An id no headline has gives an empty page. It needs `ALL_NEWS`"),
    ),
    responses(
        (status = 200, description = "The page", body = SuccessEnvelope<Headlines>),
        (status = 403, description = "`PERMISSION_DENIED`: the token's role does not grant the permission this needs; or \
                       `PLAN_REQUIRED`: the token's plan does not include the headlines after a `cursor`", body = ErrorEnvelope),
        (status = 422, description = "`VALIDATION_FAILED`: `instrumentId` or `cursor` is not a canonical UUID", body = ErrorEnvelope),
        (status = 503, description = "`NEWS_UNAVAILABLE`: try again later", body = ErrorEnvelope),
    ),
)]
async fn list_headlines(
    State(use_cases): UseCases,
    Bearer(principal): Bearer,
    ValidatedQuery(page): ValidatedQuery<HeadlinePage>,
) -> ApiResult<Headlines> {
    let input = page.into_input(principal.entitlements)?;
    let headlines = use_cases.list_headlines.execute(input).await?;
    Ok(ApiSuccess::ok("Headlines read", headlines.into()))
}
