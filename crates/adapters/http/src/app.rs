//! The public application: the documented routes under `/api/v1`, and beside them the realtime
//! gateway's route, the association files of the passkeys and the webhook of RevenueCat, wrapped in the middleware every
//! answer goes through, and the OpenAPI document built from the same routes; with it, the
//! internal app of the same binary.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use axum::routing::{MethodRouter, get_service};
use axum::{Extension, Router};
use barras_kernel::{AccessTokenVerifier, Clock};
use utoipa::openapi::schema::Schema;
use utoipa::openapi::{OpenApi, RefOr};
use utoipa_axum::router::OpenApiRouter;

use crate::association::AssociationFiles;
use crate::auth::Authenticator;
use crate::billing::SubscriptionNotices;
use crate::health::{HealthChecks, HealthProbe, health_routes};
use crate::internal::InternalApp;
use crate::metrics::Metrics;
use crate::middleware::{self, ProxyHops};
use crate::openapi::{canonical_json, document_base};
use crate::realtime::{RealtimeDescription, document_realtime};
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
}

impl HttpApp {
    /// An app that records every answer it gives in `metrics`, and serves them on its internal
    /// port under the name and the version of the service the metrics were made for.
    pub fn builder(metrics: Metrics) -> HttpAppBuilder {
        HttpAppBuilder {
            metrics,
            proxy_hops: ProxyHops::NONE,
            routes: ApiRouter::new(),
            probes: Vec::new(),
            gateways: Vec::new(),
            association_files: Vec::new(),
            notices: Vec::new(),
            authenticator: None,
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
}

/// Gathers the routes of the app. Only [`ApiRouter`] adds an operation to the document, so
/// every route is an operation but three doors': the realtime gateway's, whose 101 no operation can
/// describe, which `x-realtime` describes; the association files' and the webhook's, which the app
/// never asks for. The two health routes are always there.
pub struct HttpAppBuilder {
    metrics: Metrics,
    proxy_hops: ProxyHops,
    routes: ApiRouter,
    probes: Vec<HealthProbe>,
    /// Each time the realtime gateway was given: `build` refuses more than one.
    gateways: Vec<Gateway>,
    /// Each time the association files were given: `build` refuses more than one.
    association_files: Vec<AssociationFiles>,
    /// Each time the webhook was given: `build` refuses more than one.
    notices: Vec<SubscriptionNotices>,
    authenticator: Option<Authenticator>,
    #[cfg(any(test, feature = "testing"))]
    undocumented: Router,
}

/// The realtime gateway, as [`HttpAppBuilder::realtime`] takes it.
struct Gateway {
    route: MethodRouter,
    schemas: Vec<(String, RefOr<Schema>)>,
    description: RealtimeDescription,
}

impl HttpAppBuilder {
    /// Puts the app behind `hops` proxies, which each append the address they saw to
    /// `X-Forwarded-For`: every handler is then handed the client's address as its
    /// `ConnectInfo<SocketAddr>`, in place of the last proxy's (BAR-12 spec §3.5). None unless
    /// called.
    pub fn proxy_hops(mut self, hops: ProxyHops) -> Self {
        self.proxy_hops = hops;
        self
    }

    /// Verifies the access token of a request with `verifier`, at the time `clock` gives: the
    /// bearer guard of every signed-in route reads it. `build` refuses an app with a signed-in
    /// route unless this was called.
    pub fn authentication(
        mut self,
        verifier: Arc<dyn AccessTokenVerifier>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        self.authenticator = Some(Authenticator::new(verifier, clock));
        self
    }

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

    /// Serves and documents the realtime gateway, in one call so that neither comes without the
    /// other. `route`, the route a websocket upgrade asks for, is served at the path of
    /// `description`, written whole (`/api/v1/realtime`), with the middleware of every route;
    /// only GET and HEAD reach it, and any other method gets the router's 405. It is no
    /// operation of the document, since no operation can describe a 101: `schemas`, those of the
    /// frames the gateway sends and reads (each type's `ToSchema::schemas`, then its own), join
    /// `components.schemas`, and `description` the root of the document, as `x-realtime`.
    ///
    /// `build` refuses a second call; a path outside `/api/v1`, with a parameter or a wildcard,
    /// or of a documented route; a schema name the document holds with another shape; and a
    /// reference in a given schema to a schema the document lacks.
    pub fn realtime(
        mut self,
        route: MethodRouter,
        schemas: Vec<(String, RefOr<Schema>)>,
        description: RealtimeDescription,
    ) -> Self {
        self.gateways.push(Gateway {
            route,
            schemas,
            description,
        });
        self
    }

    /// Serves the association files of the passkeys, Apple's at
    /// [`AssociationFiles::APPLE_PATH`] and Android's at [`AssociationFiles::ANDROID_PATH`], at
    /// the root rather than under `/api/v1`, with the middleware of every route: GET and HEAD
    /// alone reach them, each a 200 as JSON with the file as its body and no envelope, and any
    /// other method gets the router's 405. Neither is an operation of the document: the app never
    /// asks for them; Apple's and Android's verifiers do (BAR-95 plan R8).
    ///
    /// `build` refuses a second call.
    pub fn association_files(mut self, files: AssociationFiles) -> Self {
        self.association_files.push(files);
        self
    }

    /// Serves the webhook of RevenueCat at [`SubscriptionNotices::PATH`], with the middleware of
    /// every route: POST alone reaches it, with a body of at most 256 KiB, handed over as it came,
    /// and any other method gets the router's 405. It is no operation of the document: RevenueCat
    /// calls it, never the app (BAR-53 spec §3.4). Its 401 carries no challenge.
    ///
    /// `build` refuses a second call.
    pub fn subscription_notices(mut self, notices: SubscriptionNotices) -> Self {
        self.notices.push(notices);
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
    /// a signed-in route in an app without authentication, the problems of the realtime
    /// gateway, and association files or a webhook given twice.
    pub fn build(self) -> Result<HttpApp, BuildError> {
        // One value for both ports, so that the public readiness route and the internal health
        // route share each run of the probes.
        let checks = HealthChecks::new(self.probes);
        let routes = health_routes(checks.clone()).merge(self.routes);
        let unauthenticated = routes.needs_authentication() && self.authenticator.is_none();
        let routes = routes
            .into_router()
            .map_err(|problems| BuildError { problems })?;
        // Merging documents drops the top-level `info` and extensions, so the routes are nested
        // into the base rather than the base merged into them, and the realtime gateway is
        // documented once the routes are in it.
        let (router, mut document) = OpenApiRouter::with_openapi(document_base())
            .nest(API_PREFIX, routes)
            .split_for_parts();
        let mut problems = Vec::new();
        if unauthenticated {
            problems.push(
                "a route is signed in, but the app has no authentication: \
                 call HttpAppBuilder::authentication"
                    .to_owned(),
            );
        }
        let mut gateways = self.gateways.into_iter();
        let door = gateways.next().map(|gateway| {
            let Gateway {
                route,
                schemas,
                description,
            } = gateway;
            let path = description.path.clone();
            problems.extend(path_problems(&path, &document));
            document_realtime(&mut document, schemas, description, &mut problems);
            (path, route)
        });
        for gateway in gateways {
            let path = &gateway.description.path;
            problems.push(format!(
                "a second realtime gateway, at {path}: the app serves one"
            ));
        }
        let files = the_only_one(
            self.association_files,
            "set of association files",
            &mut problems,
        );
        let notices = the_only_one(self.notices, "webhook of RevenueCat", &mut problems);
        if !problems.is_empty() {
            return Err(BuildError { problems });
        }
        let router = with_doors(router, door, files, notices);
        #[cfg(any(test, feature = "testing"))]
        let router = router.merge(self.undocumented);
        // On every route: the guard of each signed-in route reads it.
        let router = match self.authenticator {
            Some(authenticator) => router.layer(Extension(authenticator)),
            None => router,
        };
        let internal = InternalApp::with_checks(self.metrics.clone(), checks);
        Ok(HttpApp {
            router: middleware::wrap(router, self.metrics, self.proxy_hops),
            document,
            internal,
        })
    }
}

/// The door the app serves, the first given, and a problem for each `what` given after it.
fn the_only_one<T>(given: Vec<T>, what: &str, problems: &mut Vec<String>) -> Option<T> {
    let mut given = given.into_iter();
    let first = given.next();
    problems.extend(given.map(|_| format!("a second {what}: the app serves one")));
    first
}

/// `router` with the realtime gateway's route, the association files and the webhook beside its
/// documented routes. Before the middleware wraps the router, so that every layer applies to them as it does
/// to the documented routes. The gateway as the GET service of its path, so that GET and HEAD
/// alone reach it.
fn with_doors(
    router: Router,
    door: Option<(String, MethodRouter)>,
    files: Option<AssociationFiles>,
    notices: Option<SubscriptionNotices>,
) -> Router {
    let router = match door {
        Some((path, route)) => router.route(&path, get_service(route)),
        None => router,
    };
    let router = match files {
        Some(files) => router.merge(files.router()),
        None => router,
    };
    match notices {
        Some(notices) => router.merge(notices.router()),
        None => router,
    }
}

/// Each reason why the realtime route cannot be served at `path` beside the routes of
/// `document`, one problem each: a path outside `/api/v1`; a parameter or a wildcard, which
/// axum would read as a capture, or panic over; and the path of a documented route, which axum
/// would serve with either route, and panic over when both have a method.
fn path_problems(path: &str, document: &OpenApi) -> Vec<String> {
    let mut problems = Vec::new();
    let under_the_prefix = path
        .strip_prefix(API_PREFIX)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|rest| !rest.is_empty());
    if !under_the_prefix {
        problems.push(format!(
            "the realtime route at {path} is not under {API_PREFIX}"
        ));
    }
    let captures = path.contains(['{', '}'])
        || path
            .split('/')
            .any(|segment| segment.starts_with([':', '*']));
    if captures {
        problems.push(format!(
            "the realtime route at {path} has a parameter or a wildcard"
        ));
    }
    if document.paths.paths.contains_key(path) {
        problems.push(format!(
            "the realtime route at {path} has the path of a documented route"
        ));
    }
    problems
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
