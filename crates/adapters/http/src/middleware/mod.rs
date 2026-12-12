//! The middleware every public answer goes through, and the fallbacks it wraps.

mod client_address;
mod fallback;
mod http_metrics;
mod matched_route;
mod request_id;
mod request_log;
mod safety_net;
mod timeout;
mod upgrade;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::{from_fn, from_fn_with_state, map_response};
use tower::ServiceBuilder;
use tower::util::MapRequestLayer;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use tower_http::request_id::{PropagateRequestIdLayer, SetRequestIdLayer};

pub use client_address::ProxyHops;
#[cfg(any(test, feature = "testing"))]
pub use matched_route::MatchedRoute;
#[cfg(test)]
pub(crate) use timeout::REQUEST_TIME_LIMIT;

use crate::metrics::Metrics;

/// The largest request body read, in bytes (spec §6.4).
const BODY_LIMIT: usize = 1024 * 1024;

/// The smallest response body compressed, in bytes (spec §6.4).
const COMPRESS_FROM: u64 = 1024;

/// `router` with its fallbacks, wrapped in the stack, outermost layer first, its answers
/// recorded in `metrics`, behind `proxy_hops` proxies.
pub(crate) fn wrap(router: Router, metrics: Metrics, proxy_hops: ProxyHops) -> Router {
    router
        .fallback(fallback::route_not_found)
        // It patches only the routes registered before it, so it is the last routing call.
        .method_not_allowed_fallback(fallback::method_not_allowed)
        // `layer`, not `route_layer`, so that the answers of the fallbacks go through the stack
        // too. axum applies it inside each route, after routing, where the template is known.
        .layer(
            ServiceBuilder::new()
                // First, so that no layer or handler ever reads the address of a proxy as the
                // client's.
                .layer(MapRequestLayer::new(client_address::with_client_address(
                    proxy_hops,
                )))
                // The next layer keeps whatever id the header holds.
                .layer(MapRequestLayer::new(request_id::drop_invalid_request_id))
                .layer(SetRequestIdLayer::x_request_id(
                    request_id::MakeRequestUuidV7,
                ))
                // Inside the layer that sets the id, so that its span has it, and outside every
                // layer that answers or changes a status, so that it logs the status sent.
                .layer(request_log::request_log())
                // Outside every layer that writes an answer of its own, so that each carries
                // the id: the panic handler's, the safety net's.
                .layer(PropagateRequestIdLayer::x_request_id())
                // Outside every layer that answers or changes a status, so that it counts the
                // status the caller gets.
                .layer(from_fn_with_state(
                    metrics,
                    http_metrics::record_http_metrics,
                ))
                .layer(map_response(safety_net::envelope_safety_net))
                // Inside the request log, the id, the metrics and the safety net, so that a
                // timeout is logged, counted and carries the request id; outside compression, the
                // panic handler and the body limit, so that it bounds all a handler does.
                .layer(from_fn(timeout::limit_request_time))
                // Right outside compression, the one layer that reads `Accept-Encoding`: an
                // upgrade's 101 has no body to encode, and the 406 the next layer would make of
                // it when the header refuses every encoding still upgrades the connection.
                .layer(MapRequestLayer::new(
                    upgrade::drop_accept_encoding_of_upgrades,
                ))
                // An `Accept-Encoding` that refuses every encoding, such as `identity;q=0`,
                // still runs the handler: this layer then changes only the status of its answer
                // to 406, and the safety net above replaces the body.
                .layer(CompressionLayer::new().compress_when(compress_when()))
                .layer(CatchPanicLayer::custom(fallback::handle_panic))
                // It only sets the limit: the extractor that reads the body answers 413.
                .layer(DefaultBodyLimit::max(BODY_LIMIT)),
        )
}

/// tower-http's three default exclusions, with bodies under 1 KiB sent as they are (spec
/// §6.4). A body of unknown length is compressed.
fn compress_when() -> impl Predicate {
    SizeAbove::new(COMPRESS_FROM)
        .and(NotForContentType::GRPC)
        .and(NotForContentType::IMAGES)
        .and(NotForContentType::SSE)
}
