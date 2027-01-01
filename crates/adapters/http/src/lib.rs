//! HTTP adapter exposing the application over REST.
//!
//! # Adding a route
//!
//! A module's routes live in `src/<module>/routes.rs` of this crate, and its DTOs in
//! `src/<module>/dto/`. A handler is thin: it takes its body with [`ValidatedJson`] and its
//! query with [`ValidatedQuery`], calls one use case, and answers an [`ApiResult`], into which
//! `?` turns the module's error. Its `#[utoipa::path]` has one tag, a summary (the first line
//! of its doc comment), a description on every response, `SuccessEnvelope<T>` on its 2xx and
//! `ErrorEnvelope` on every error status it can return. [`ApiRouter::route`] adds the handlers
//! of one path, gathered by `routes!`, with their [`Access`] and the route's own error codes:
//! those of the module errors it can return, and `VALIDATION_FAILED` when it takes a validating
//! extractor, never one of [`COMMON_ERROR_CODES`].
//!
//! ```
//! use barras_adapter_http::{
//!     Access, ApiError, ApiResult, ApiRouter, ApiSuccess, ErrorEnvelope, SuccessEnvelope,
//!     ValidatedJson,
//! };
//! use garde::Validate;
//! use serde::{Deserialize, Serialize};
//! use utoipa::ToSchema;
//! use utoipa_axum::routes;
//!
//! /// A goal to create.
//! #[derive(Deserialize, Validate, ToSchema)]
//! #[serde(rename_all = "camelCase")]
//! struct NewGoal {
//!     #[garde(length(min = 1, max = 80))]
//!     display_name: String,
//! }
//!
//! /// A goal.
//! #[derive(Serialize, ToSchema)]
//! #[serde(rename_all = "camelCase")]
//! struct Goal {
//!     display_name: String,
//! }
//!
//! /// Create a goal.
//! #[utoipa::path(
//!     post,
//!     path = "/goals",
//!     tag = "goals",
//!     request_body = NewGoal,
//!     responses(
//!         (status = 201, description = "The goal created", body = SuccessEnvelope<Goal>),
//!         (status = 422, description = "A field failed validation", body = ErrorEnvelope),
//!     ),
//! )]
//! async fn create_goal(ValidatedJson(goal): ValidatedJson<NewGoal>) -> ApiResult<Goal> {
//!     // A real handler hands the DTO to its use case, and `?` answers the module's error.
//!     let goal = Goal { display_name: goal.display_name };
//!     Ok(ApiSuccess::created("Goal created", goal))
//! }
//!
//! let routes: ApiRouter = ApiRouter::new().route(
//!     routes!(create_goal),
//!     Access::public(),
//!     &[ApiError::VALIDATION_FAILED],
//! );
//! # use barras_adapter_http::{HttpApp, Metrics, ServiceInfo, metadata_problems};
//! # let metrics = Metrics::new(ServiceInfo { name: "barras-api", version: "0.1.0" }).unwrap();
//! # let app = HttpApp::builder(metrics).routes(routes).build().unwrap();
//! # assert_eq!(metadata_problems(app.openapi()), Vec::<String>::new());
//! ```
//!
//! The app takes the router with [`HttpAppBuilder::routes`], in `build_app` of `barras-api`.
//! Then run `just openapi` and commit `openapi.json`: `just openapi-check` fails until then.
//!
//! # Serving the realtime gateway
//!
//! The realtime adapter builds the gateway's route, its state given, and `barras-api` hands it
//! to the app with [`HttpAppBuilder::realtime`], with the schemas of the gateway's frames and
//! the [`RealtimeDescription`] that the document holds as `x-realtime`. The one call serves the
//! route at the description's path, through the middleware of every route, and documents it,
//! so neither comes without the other. Only GET and HEAD reach the route. Every request is
//! handed its client's address, which a handler takes as `ConnectInfo<SocketAddr>`: its peer's,
//! the loopback address through `TestClient`, or behind the proxies of
//! [`HttpAppBuilder::proxy_hops`] the address their `X-Forwarded-For` gives, with port 0.
//!
//! ```
//! use std::net::SocketAddr;
//!
//! use axum::extract::{ConnectInfo, State};
//! use axum::routing::get;
//! use barras_adapter_http::{ApiError, HttpApp, RealtimeChannel, RealtimeDescription};
//! use serde::Serialize;
//! use utoipa::{PartialSchema, ToSchema};
//!
//! /// A price, at most one a second.
//! #[derive(Serialize, ToSchema)]
//! #[serde(rename_all = "camelCase")]
//! struct TickEvent {
//!     symbol: String,
//! }
//!
//! #[derive(Clone)]
//! struct Gateway;
//!
//! // A real handler also takes axum's `WebSocketUpgrade`, and answers with its `on_upgrade`.
//! async fn connect(
//!     State(_gateway): State<Gateway>,
//!     ConnectInfo(_peer): ConnectInfo<SocketAddr>,
//! ) {
//! }
//!
//! let route = get(connect).with_state(Gateway);
//! // Each type's own schema, after those it refers to.
//! let mut schemas = Vec::new();
//! TickEvent::schemas(&mut schemas);
//! schemas.push((TickEvent::name().into_owned(), TickEvent::schema()));
//! let description = RealtimeDescription {
//!     path: "/api/v1/realtime".to_owned(),
//!     channels: vec![RealtimeChannel {
//!         name: "market:{symbol}".to_owned(),
//!         events: vec!["TickEvent".to_owned()],
//!     }],
//!     client_frames: Vec::new(),
//!     close_codes: Vec::new(),
//!     error_codes: vec![ApiError::RATE_LIMITED.to_owned()],
//! };
//! # use barras_adapter_http::{Metrics, ServiceInfo, metadata_problems};
//! # let metrics = Metrics::new(ServiceInfo { name: "barras-api", version: "0.1.0" }).unwrap();
//! let app = HttpApp::builder(metrics)
//!     .realtime(route, schemas, description)
//!     .build()
//!     .unwrap();
//! # assert_eq!(metadata_problems(app.openapi()), Vec::<String>::new());
//! ```
//!
//! # Serving the association files
//!
//! The passkeys' association files are the one other door: `barras-api` writes them once at
//! start, with [`AssociationFiles::new`], from the iOS apps and the Android apps that may use the
//! domain's passkeys, and hands them to the app with [`HttpAppBuilder::association_files`].
//! Apple's is served at [`AssociationFiles::APPLE_PATH`] and Android's at
//! [`AssociationFiles::ANDROID_PATH`], at the root of the domain rather than under `/api/v1`,
//! through the middleware of every route: GET and HEAD alone reach them, each a 200 as JSON with
//! the file as its body, no envelope and never a redirect. Neither is in the document, since the
//! app never asks for them.
//!
//! ```
//! use barras_adapter_http::{AssociationFiles, HttpApp};
//!
//! // The SHA-256 of the certificate that signs the Android app.
//! let fingerprint = [0x6d; 32];
//! let files = AssociationFiles::new(
//!     ["ABCDE12345.com.example.app"],
//!     [("com.example.app", fingerprint)],
//! );
//! # use barras_adapter_http::{Metrics, ServiceInfo, metadata_problems};
//! # let metrics = Metrics::new(ServiceInfo { name: "barras-api", version: "0.1.0" }).unwrap();
//! let app = HttpApp::builder(metrics).association_files(files).build().unwrap();
//! # assert_eq!(metadata_problems(app.openapi()), Vec::<String>::new());
//! # assert!(!app.openapi().paths.paths.contains_key(AssociationFiles::APPLE_PATH));
//! ```

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

mod app;
mod association;
mod auth;
mod billing;
mod budgets;
mod capital;
mod envelope;
mod error;
mod extract;
mod goals;
mod health;
mod identity;
mod indicators;
mod internal;
mod made;
mod markets;
mod metrics;
mod middleware;
mod news;
mod openapi;
mod person_limits;
mod realtime;
mod refusals;
mod router;
mod server;
mod settings;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;
mod timestamp;

pub use app::{BuildError, HttpApp, HttpAppBuilder, ServiceInfo};
pub use association::AssociationFiles;
pub use auth::SignedIn;
pub use billing::{BillingUseCases, SubscriptionNotices, billing_routes};
pub use budgets::{BudgetsUseCases, budgets_routes};
pub use capital::{
    CapitalUseCases, DraftUseCases, RepetitionUseCases, TransactionUseCases, TransferUseCases,
    capital_routes,
};
pub use envelope::{ApiResult, ApiSuccess, ErrorEnvelope, NoData, SuccessEnvelope};
pub use error::{ApiError, FieldErrors};
pub use extract::{PathIds, ValidatedJson, ValidatedQuery};
pub use goals::{GoalsUseCases, goals_routes};
pub use health::{Criticality, HealthProbe};
pub use identity::{IdentityUseCases, identity_routes};
pub use indicators::{IndicatorsUseCases, indicators_routes};
pub use internal::InternalApp;
pub use markets::{MarketsUseCases, TrackerUseCases, markets_routes, tracker_routes};
pub use metrics::{Metrics, MetricsError};
// What the test client reads; the metrics layer records it on every build.
#[cfg(any(test, feature = "testing"))]
pub use middleware::MatchedRoute;
pub use middleware::ProxyHops;
pub use news::{NewsUseCases, news_routes};
pub use openapi::{COMMON_ERROR_CODES, canonical_json, metadata_problems};
pub use realtime::{CloseCode, RealtimeChannel, RealtimeDescription};
pub use router::{Access, ApiRouter};
pub use server::{Listener, ServeError, bind, serve_api, serve_internal};
pub use settings::{SettingsUseCases, settings_routes};
