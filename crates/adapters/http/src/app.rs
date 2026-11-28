//! The public application: the documented routes under `/api/v1`, and the one upgrade route
//! beside them, wrapped in the middleware every answer goes through, and the OpenAPI document
//! built from the same routes; with it, the internal app of the same binary.

use std::error::Error;
use std::fmt;

use axum::Router;
use axum::routing::MethodRouter;
use utoipa::openapi::schema::Schema;
use utoipa::openapi::{OpenApi, RefOr};
use utoipa_axum::router::OpenApiRouter;

use crate::health::{HealthChecks, HealthProbe, health_routes};
use crate::internal::InternalApp;
use crate::metrics::Metrics;
use crate::middleware;
use crate::openapi::{canonical_json, document_base};
use crate::realtime::{RealtimeDescription, RealtimeEvents, document_events};
use crate::router::ApiRouter;

/// Every public route lives under it (ADR-0005).
const API_PREFIX: &str = "/api/v1";

/// The binary that serves the app, as it names itself to operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceInfo {
    pub name: &'static str,
    pub version: &'static str,
}

/// The public API, ready to serve, with its OpenAPI document and the internal app.
pub struct HttpApp {
    router: Router,
    document: OpenApi,
    internal: InternalApp,
    /// The path of the upgrade route, which the test client's route guard lets through.
    #[cfg(any(test, feature = "testing"))]
    upgrade_path: Option<String>,
}

impl HttpApp {
    /// An app that records every answer it gives in `metrics`, and serves them on its internal
    /// port under the name and the version of the service the metrics were made for.
    pub fn builder(metrics: Metrics) -> HttpAppBuilder {
        HttpAppBuilder {
            metrics,
            routes: ApiRouter::new(),
            probes: Vec::new(),
            upgrades: Vec::new(),
            realtime: Vec::new(),
            #[cfg(any(test, feature = "testing"))]
            undocumented: Router::new(),
        }
    }

    /// The document of every route the app serves under `/api/v1`.
    pub fn openapi(&self) -> &OpenApi {
        &self.document
    }

    /// The document as it is committed: see [`canonical_json`].
    pub fn openapi_json(&self) -> Result<String, serde_json::Error> {
        canonical_json(&self.document)
    }

    /// The internal port's app: the detail of the same probes, and the metrics.
    pub fn internal(&self) -> &InternalApp {
        &self.internal
    }

    pub(crate) fn router(&self) -> Router {
        self.router.clone()
    }

    /// The path of the upgrade route, when the app has one.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn upgrade_path(&self) -> Option<&str> {
        self.upgrade_path.as_deref()
    }
}

/// Gathers the routes of the app. Only [`ApiRouter`] adds one to the document, so every route
/// is documented but the upgrade route, which no operation can describe. The two health routes
/// are always there.
pub struct HttpAppBuilder {
    metrics: Metrics,
    routes: ApiRouter,
    probes: Vec<HealthProbe>,
    /// Each upgrade route given, with its path: `build` refuses more than one.
    upgrades: Vec<(String, MethodRouter)>,
    /// Each time the realtime events were given: `build` refuses more than one.
    realtime: Vec<RealtimeEvents>,
    #[cfg(any(test, feature = "testing"))]
    undocumented: Router,
}

impl HttpAppBuilder {
    /// Adds `routes`, served and documented under `/api/v1`.
    pub fn routes(mut self, routes: ApiRouter) -> Self {
        self.routes = self.routes.merge(routes);
        self
    }

    /// Adds a dependency for readiness to check, on the public port and on the internal one.
    pub fn probe(mut self, probe: HealthProbe) -> Self {
        self.probes.push(probe);
        self
    }

    /// Serves `route` at `path`, written whole (`/api/v1/realtime`), with the middleware of
    /// every route, and leaves it out of the document's operations: the route a websocket
    /// upgrade asks for, whose answer is a 101 that no operation can describe. The app serves
    /// one: `build` refuses a second, a path outside `/api/v1`, and the path of a documented
    /// route.
    pub fn upgrade_route(mut self, path: &str, route: MethodRouter) -> Self {
        self.upgrades.push((path.to_owned(), route));
        self
    }

    /// Documents the realtime gateway: `schemas`, those of the frames it sends and reads (each
    /// type's `ToSchema::schemas`, then its own), join `components.schemas`, and `description`
    /// the root of the document, as `x-realtime`. `build` refuses a schema name the document
    /// holds with another shape, events given a second time, and a description whose path is
    /// not the upgrade route's.
    pub fn realtime_events(
        mut self,
        schemas: Vec<(String, RefOr<Schema>)>,
        description: RealtimeDescription,
    ) -> Self {
        self.realtime.push(RealtimeEvents {
            schemas,
            description,
        });
        self
    }

    /// Serves `route` at `path` under `/api/v1`, with the middleware of every route, and
    /// leaves it out of the document: the bad case the test client's route guard exists for.
    #[cfg(any(test, feature = "testing"))]
    pub fn undocumented_route(mut self, path: &str, route: MethodRouter) -> Self {
        self.undocumented = self
            .undocumented
            .route(&format!("{API_PREFIX}{path}"), route);
        self
    }

    /// The app, or every problem `ApiRouter` recorded about a route the document cannot
    /// describe: an app that would serve such a route is not built. Once the routes have none,
    /// the problems of the upgrade route and of the realtime events.
    pub fn build(self) -> Result<HttpApp, BuildError> {
        // One value for both ports, so that the public readiness route and the internal health
        // route share each run of the probes.
        let checks = HealthChecks::new(self.probes);
        let routes = health_routes(checks.clone())
            .merge(self.routes)
            .into_router()
            .map_err(|problems| BuildError { problems })?;
        // Merging documents drops the top-level `info` and extensions, so the routes are nested
        // into the base rather than the base merged into them, and the realtime events are
        // added to the document once the routes are in it.
        let (router, mut document) = OpenApiRouter::with_openapi(document_base())
            .nest(API_PREFIX, routes)
            .split_for_parts();
        let mut problems = Vec::new();
        let upgrade = one_upgrade_route(self.upgrades, &document, &mut problems);
        let mut realtime = self.realtime.into_iter();
        if let Some(events) = realtime.next() {
            let upgrade_path = upgrade.as_ref().map(|(path, _)| path.as_str());
            document_events(&mut document, events, upgrade_path, &mut problems);
        }
        for _ in realtime {
            let problem =
                "the realtime events are given a second time: the app documents them once";
            problems.push(problem.to_owned());
        }
        if !problems.is_empty() {
            return Err(BuildError { problems });
        }
        #[cfg(any(test, feature = "testing"))]
        let upgrade_path = upgrade.as_ref().map(|(path, _)| path.clone());
        // Before the middleware wraps the router, so that every layer applies to it as it does
        // to the documented routes.
        let router = match upgrade {
            Some((path, route)) => router.route(&path, route),
            None => router,
        };
        #[cfg(any(test, feature = "testing"))]
        let router = router.merge(self.undocumented);
        let internal = InternalApp::with_checks(self.metrics.clone(), checks);
        Ok(HttpApp {
            router: middleware::wrap(router, self.metrics),
            document,
            internal,
            #[cfg(any(test, feature = "testing"))]
            upgrade_path,
        })
    }
}

/// The first of `upgrades`, given the `document` of the routes, with a problem in `problems`
/// for each upgrade route after it, and for its path when it is not under `/api/v1` or is the
/// path of a documented route: axum would answer that path's methods with either route, and
/// panic when both have one.
fn one_upgrade_route(
    upgrades: Vec<(String, MethodRouter)>,
    document: &OpenApi,
    problems: &mut Vec<String>,
) -> Option<(String, MethodRouter)> {
    let mut upgrades = upgrades.into_iter();
    let first = upgrades.next()?;
    for (path, _) in upgrades {
        problems.push(format!(
            "a second upgrade route, at {path}: the app serves one"
        ));
    }
    let path = &first.0;
    let under_the_prefix = path
        .strip_prefix(API_PREFIX)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|rest| !rest.is_empty());
    if !under_the_prefix {
        problems.push(format!(
            "the upgrade route at {path} is not under {API_PREFIX}"
        ));
    }
    if document.paths.paths.contains_key(path) {
        problems.push(format!(
            "the upgrade route at {path} has the path of a documented route"
        ));
    }
    Some(first)
}

/// The routes of an app that the OpenAPI document cannot describe, one problem each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildError {
    problems: Vec<String>,
}

impl BuildError {
    pub fn problems(&self) -> &[String] {
        &self.problems
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the OpenAPI document cannot describe every route:")?;
        for problem in &self.problems {
            write!(f, "\n{problem}")?;
        }
        Ok(())
    }
}

impl Error for BuildError {}
