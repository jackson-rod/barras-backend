//! An in-process client for the public app, the route guard of spec §9.3, a guard on the error
//! answers of a route, and a guard on the keys of a validation failure.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::header::CONTENT_TYPE;
use axum::http::response::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, Request};
use serde_json::Value;
use tower::ServiceExt;
use utoipa::openapi::OpenApi;
use utoipa::openapi::extensions::Extensions;

use crate::app::HttpApp;
use crate::association::AssociationFiles;
use crate::billing::SubscriptionNotices;
use crate::error::ApiError;
use crate::extract::{camel_case, is_json};
use crate::internal::InternalApp;
use crate::middleware::MatchedRoute;
use crate::openapi::{X_COMMON_ERROR_CODES, X_ERROR_CODES, operations};
use crate::realtime::{RealtimeDescription, X_REALTIME};

/// Each code of `x-common-error-codes` with the status the adapter answers it at: any route can
/// give these answers, so no operation documents them. Pairs rather than a list of statuses, so
/// that a route's own code at one of these statuses, such as an `Unavailable` module error at
/// 503, and a common code at the status of another, such as the `INTERNAL_ERROR` the safety net
/// makes of a layer's bare 503, both need the status documented. Sorted.
const COMMON_ANSWERS: [(&str, u16); 9] = [
    (ApiError::INTERNAL_ERROR, 500),
    (ApiError::MALFORMED_REQUEST, 400),
    (ApiError::METHOD_NOT_ALLOWED, 405),
    (ApiError::NOT_ACCEPTABLE, 406),
    (ApiError::PAYLOAD_TOO_LARGE, 413),
    (ApiError::REQUEST_BODY_TIMEOUT, 408),
    (ApiError::REQUEST_TIMEOUT, 503),
    (ApiError::ROUTE_NOT_FOUND, 404),
    (ApiError::UNSUPPORTED_MEDIA_TYPE, 415),
];

/// The peer's address a request sent in process is handed, as the server hands each request
/// its own: no connection carries it, so it comes from the loopback address, port 0. The app's
/// middleware replaces it with the client's behind proxies, as on a socket.
const IN_PROCESS_PEER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// Sends requests to an app in-process, through the whole stack of middleware, and fails the
/// test when a route the OpenAPI document does not have served one, the three doors aside, the
/// realtime gateway's route, the association files' and the webhook's: so any test that reaches a route
/// registered around `ApiRouter::route` fails, naming it. Each request is handed the loopback
/// address as its peer's, as the server hands each its peer's, so that a handler that reads it
/// answers as it would on a socket.
///
/// It also fails the test when a route the document has answers an error envelope whose
/// `error.code` neither the operation's `x-error-codes` nor the document's
/// `x-common-error-codes` lists, or whose status the operation documents neither as itself,
/// nor as its range such as `4XX`, nor with `default`, unless the answer is a common code at
/// its own status, such as `REQUEST_TIMEOUT` at 503: the document would otherwise hide from the
/// app an answer it must handle. The realtime route, which no operation describes, passes the
/// route guard by GET and HEAD alone, the methods that reach it, and may answer an error
/// envelope only with a code that the `errorCodes` of `x-realtime` lists, or with a common code
/// at its own status: `x-realtime` documents no status. The association files pass it by GET
/// and HEAD alone too, and may answer an error envelope only with a common code at its own
/// status: they have no code of their own. The webhook of RevenueCat passes it by POST alone, and
/// may answer an error envelope only with a code of its own or a common one, each at its status.
///
/// And it fails the test when a validation failure has a key in `error.fields` with a name
/// that holds `_`, a Rust name where every JSON name is camelCase (spec §4.2), or, answered to
/// a JSON body, a key that names neither a member of that body, nor a parameter of the query
/// string, nor a field missing from an object of the body: the app finds the field to flag by
/// that key, so a key spelled otherwise flags nothing.
pub struct TestClient {
    router: Router,
    /// What the OpenAPI document says of the app; `None` for the internal app, whose routes
    /// the document does not have, by design.
    document: Option<Documented>,
}

impl TestClient {
    pub fn new(app: &HttpApp) -> Self {
        Self {
            router: app.router(),
            document: Some(Documented::of(app.openapi())),
        }
    }

    /// A client of the internal app, with no route guard: its routes are not in the OpenAPI
    /// document, by design.
    pub fn internal(app: &InternalApp) -> Self {
        Self {
            router: app.router(),
            document: None,
        }
    }

    pub async fn get(&self, path: &str) -> TestResponse {
        self.send(TestRequest::new("GET", path)).await
    }

    pub async fn send(&self, request: TestRequest) -> TestResponse {
        let sent = request.json_body();
        let parameters = request.query_parameters();
        let Ok(response) = self.router.clone().oneshot(request.into_http()).await;
        let (parts, body) = response.into_parts();
        let body = to_bytes(body, usize::MAX).await.unwrap();
        let response = TestResponse::new(parts, body);
        if let (Some(served), Some(document)) = (response.matched_route(), &self.document) {
            document.hold(served, &response);
        }
        hold_the_keys(&response, sent.as_ref(), &parameters);
        response
    }
}

/// What the OpenAPI document of an app says of the routes that can serve a request.
struct Documented {
    /// Each operation, by its method and its path template.
    operations: BTreeMap<(String, String), DocumentedErrors>,
    /// `x-common-error-codes`: the codes any route can answer.
    common_codes: BTreeSet<String>,
    /// The realtime gateway's route, which no operation describes.
    realtime: Option<RealtimeRoute>,
}

/// A route that no operation describes, which GET and HEAD alone reach, or POST alone the webhook.
enum Door<'a> {
    /// The realtime gateway's, described by `x-realtime`.
    Realtime(&'a RealtimeRoute),
    /// One of the two association files of the passkeys, served at a path of the adapter's.
    AssociationFile,
    /// The webhook of RevenueCat, served at a path of the adapter's.
    Webhook,
}

impl Door<'_> {
    /// Whether a request of `method` reaches it.
    fn is_reached_by(&self, method: &Method) -> bool {
        match self {
            Self::Realtime(_) | Self::AssociationFile => {
                method == Method::GET || method == Method::HEAD
            }
            Self::Webhook => method == Method::POST,
        }
    }
}

/// What `x-realtime` says of the realtime gateway's route.
struct RealtimeRoute {
    path: String,
    /// Its `errorCodes`: the codes of the upgrade request's own answers.
    codes: BTreeSet<String>,
}

/// What an operation documents of its error answers.
struct DocumentedErrors {
    /// `x-error-codes`: the codes of its own.
    codes: BTreeSet<String>,
    /// The keys of its responses: statuses, ranges such as `4XX`, and `default`.
    statuses: BTreeSet<String>,
}

impl Documented {
    fn of(document: &OpenApi) -> Self {
        let operations = operations(document)
            .into_iter()
            .map(|(path, method, operation)| {
                let errors = DocumentedErrors {
                    codes: codes_at(operation.extensions.as_ref(), X_ERROR_CODES),
                    statuses: operation.responses.responses.keys().cloned().collect(),
                };
                ((method.to_owned(), path.to_owned()), errors)
            })
            .collect();
        let realtime = RealtimeDescription::of(document)
            .and_then(Result::ok)
            .map(|described| RealtimeRoute {
                path: described.path,
                codes: described.error_codes.into_iter().collect(),
            });
        Self {
            operations,
            common_codes: codes_at(document.extensions.as_ref(), X_COMMON_ERROR_CODES),
            realtime,
        }
    }

    /// Holds `response` to what the document says of the route that `served` the request: a
    /// door, by a method that reaches it, or the operation of that method and path.
    fn hold(&self, served: &MatchedRoute, response: &TestResponse) {
        match self.door_at(&served.template) {
            Some(door) if door.is_reached_by(&served.method) => {
                self.hold_the_door_error(served, &door, response)
            }
            _ => {
                let operation = self.operation(served);
                self.hold_the_error(served, operation, response);
            }
        }
    }

    /// The door served at `template`, if any.
    fn door_at(&self, template: &str) -> Option<Door<'_>> {
        if [AssociationFiles::APPLE_PATH, AssociationFiles::ANDROID_PATH].contains(&template) {
            return Some(Door::AssociationFile);
        }
        if template == SubscriptionNotices::PATH {
            return Some(Door::Webhook);
        }
        let realtime = self.realtime.as_ref()?;
        (realtime.path == template).then_some(Door::Realtime(realtime))
    }

    /// When `response` is an error envelope, its code is a common one at the status the
    /// adapter gives it, or one that `x-realtime` lists for the realtime route, at any status:
    /// no door documents a status, and an association file has no code of its own. The webhook's are
    /// in the adapter's code.
    fn hold_the_door_error(&self, served: &MatchedRoute, door: &Door<'_>, response: &TestResponse) {
        let Some(code) = response.error_code() else {
            return;
        };
        let route = format!("{} {}", served.method, served.template);
        let status = response.status;
        if self.common_codes.contains(&code) {
            if !COMMON_ANSWERS.contains(&(code.as_str(), status)) {
                let why = match door {
                    Door::Realtime(_) => format!("which {X_REALTIME} cannot document"),
                    Door::AssociationFile | Door::Webhook => {
                        "which no document describes".to_owned()
                    }
                };
                panic!(
                    "{route} answered {status} {code}, a common code at another status than its \
                     own, {why}"
                );
            }
            return;
        }
        match door {
            Door::Realtime(realtime) if !realtime.codes.contains(&code) => panic!(
                "{route} answered {status} {code}, a code that neither the errorCodes of \
                 {X_REALTIME} nor {X_COMMON_ERROR_CODES} lists: give it to the realtime \
                 description among the codes of the upgrade"
            ),
            Door::Realtime(_) => {}
            Door::Webhook => assert!(
                SubscriptionNotices::CODES.contains(&(code.as_str(), status)),
                "{route} answered {status} {code}, which is no answer of the webhook's: give it to \
                 SubscriptionNotices::CODES"
            ),
            Door::AssociationFile => panic!(
                "{route} answered {status} {code}, a code that {X_COMMON_ERROR_CODES} does not \
                 list: an association file answers no code of its own"
            ),
        }
    }

    /// The operation that documents the route that `served` the request; the test fails when
    /// the document has none.
    fn operation(&self, served: &MatchedRoute) -> &DocumentedErrors {
        let find = |method: &str| {
            let key = (method.to_owned(), served.template.clone());
            self.operations.get(&key)
        };
        find(served.method.as_str())
            // axum serves `HEAD` with the `GET` handler of a path that has no `HEAD` of its own.
            .or_else(|| find("GET").filter(|_| served.method == Method::HEAD))
            .unwrap_or_else(|| {
                panic!(
                    "{} {} served the request, and the OpenAPI document has no such operation: \
                     register the route with ApiRouter::route",
                    served.method, served.template
                )
            })
    }

    /// When `response` is an error envelope, its code is one that `operation` or the document
    /// lists, and its status one that `operation` documents, unless the answer is a common code
    /// at its own status.
    fn hold_the_error(
        &self,
        served: &MatchedRoute,
        operation: &DocumentedErrors,
        response: &TestResponse,
    ) {
        let Some(code) = response.error_code() else {
            return;
        };
        let route = format!("{} {}", served.method, served.template);
        let status = response.status;
        if !operation.codes.contains(&code) && !self.common_codes.contains(&code) {
            panic!(
                "{route} answered {status} {code}, a code that neither its {X_ERROR_CODES} nor \
                 {X_COMMON_ERROR_CODES} lists: give it to ApiRouter::route among the codes of \
                 the route"
            );
        }
        let common_answer = COMMON_ANSWERS.contains(&(code.as_str(), status));
        if !documents(&operation.statuses, status) && !common_answer {
            panic!(
                "{route} answered {status} {code}, a status that its operation does not \
                 document: give the handler's #[utoipa::path] a {status} response with the \
                 ErrorEnvelope body"
            );
        }
    }
}

/// The codes listed at `key` of `extensions`; none when there is no such list.
fn codes_at(extensions: Option<&Extensions>, key: &str) -> BTreeSet<String> {
    extensions
        .and_then(|extensions| extensions.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// Whether `statuses`, the keys of an operation's responses, document `status`: as itself, as
/// its range (`4XX` for 409), or with `default`, which stands for every status the others do not
/// name (OpenAPI 3.1, the Responses Object).
fn documents(statuses: &BTreeSet<String>, status: u16) -> bool {
    let range = format!("{}XX", status / 100);
    [status.to_string(), range, "default".to_owned()]
        .iter()
        .any(|key| statuses.contains(key))
}

/// On a 422 `VALIDATION_FAILED`, no name in a key of `error.fields` may hold `_`. To a JSON
/// body, `sent`, each key must also name a member of it, one of the `parameters` of the query
/// string, or a field missing from an object of `sent`, whatever its message: a rule such as
/// garde's `required` reports a field that was not sent too.
fn hold_the_keys(response: &TestResponse, sent: Option<&Value>, parameters: &BTreeSet<String>) {
    if response.status != 422
        || response.error_code().as_deref() != Some(ApiError::VALIDATION_FAILED)
    {
        return;
    }
    let answer = response.json();
    let keys = answer["error"]["fields"].as_object().into_iter().flatten();
    for (key, _) in keys {
        if let Some(name) = key.split('.').find(|name| name.contains('_')) {
            panic!(
                "error.fields has the key {key}, whose name {name} is a Rust name: name each \
                 field as JSON does, in camelCase"
            );
        }
        let Some(sent) = sent else {
            continue;
        };
        if member(sent, key).is_none() && !parameters.contains(key) && !is_missing_from(sent, key) {
            panic!(
                "error.fields has the key {key}, which names no member of the body that was \
                 sent: key a field by its path in the body, its JSON names in camelCase"
            );
        }
    }
}

/// Whether `key` names a field missing from an object of `body`: a name, never an index, after
/// the path of an object that holds the name neither as it is nor in camelCase. An object that
/// holds it in camelCase makes the key the Rust spelling of a field that was sent.
fn is_missing_from(body: &Value, key: &str) -> bool {
    let (parent, name) = key.rsplit_once('.').unwrap_or(("", key));
    !name.contains('[')
        && member(body, parent)
            .and_then(Value::as_object)
            .is_some_and(|object| {
                !object.contains_key(name) && !object.contains_key(&camel_case(name))
            })
}

/// The member of `body` at `key`, a path such as `address.zip` or `tags[1]`; the empty key is
/// the body itself.
fn member<'body>(body: &'body Value, key: &str) -> Option<&'body Value> {
    let mut value = body;
    for segment in key.split('.') {
        let (name, mut indices) = segment.split_at(segment.find('[').unwrap_or(segment.len()));
        if !name.is_empty() {
            value = value.as_object()?.get(name)?;
        }
        while !indices.is_empty() {
            let (index, rest) = indices.strip_prefix('[')?.split_once(']')?;
            value = value.as_array()?.get(index.parse::<usize>().ok()?)?;
            indices = rest;
        }
    }
    Some(value)
}

/// A request to send: a method, a path with its query, headers and a body.
pub struct TestRequest {
    method: Method,
    path: String,
    headers: HeaderMap,
    body: Bytes,
    streamed: bool,
}

impl TestRequest {
    /// An empty request.
    pub fn new(method: &str, path: &str) -> Self {
        Self {
            method: Method::from_bytes(method.as_bytes()).unwrap(),
            path: path.to_owned(),
            headers: HeaderMap::new(),
            body: Bytes::new(),
            streamed: false,
        }
    }

    /// Adds a header, after any other of the same name.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        let name = HeaderName::from_bytes(name.as_bytes()).unwrap();
        let value = HeaderValue::from_bytes(value.as_bytes()).unwrap();
        self.headers.append(name, value);
        self
    }

    /// `body` as JSON, with its content type.
    pub fn json(mut self, body: &Value) -> Self {
        let json = HeaderValue::from_static("application/json");
        self.headers.insert(CONTENT_TYPE, json);
        self.body(serde_json::to_vec(body).unwrap())
    }

    /// `body` as it is, with no content type.
    pub fn body(mut self, body: impl Into<Bytes>) -> Self {
        self.body = body.into();
        self
    }

    /// Sends the body as a stream whose length is not known before it ends, as a client that
    /// streams its body does, rather than as a body of known length.
    pub fn streamed(mut self) -> Self {
        self.streamed = true;
        self
    }

    /// The names of the parameters of the query string.
    fn query_parameters(&self) -> BTreeSet<String> {
        let query = self.path.split_once('?').map_or("", |(_, query)| query);
        form_urlencoded::parse(query.as_bytes())
            .map(|(name, _)| name.into_owned())
            .collect()
    }

    /// The body, when it is sent as JSON and is JSON.
    fn json_body(&self) -> Option<Value> {
        if !is_json(&self.headers) {
            return None;
        }
        serde_json::from_slice(&self.body).ok()
    }

    pub(super) fn into_http(self) -> Request<Body> {
        let body = Body::from(self.body);
        let body = if self.streamed {
            // A stream tells nothing of its length, so no layer below can know it in advance.
            Body::from_stream(body.into_data_stream())
        } else {
            body
        };
        let mut request = Request::builder()
            .method(self.method)
            .uri(self.path)
            .extension(ConnectInfo(IN_PROCESS_PEER))
            .body(body)
            .unwrap();
        *request.headers_mut() = self.headers;
        request
    }
}

/// What the app answered, its body read whole.
pub struct TestResponse {
    pub status: u16,
    headers: HeaderMap,
    body: Bytes,
    matched_route: Option<MatchedRoute>,
}

impl TestResponse {
    /// The answer whose head is `parts`, its body read whole, with the route that served it
    /// when a route of an app in this process did.
    pub(super) fn new(parts: Parts, body: Bytes) -> Self {
        Self {
            status: parts.status.as_u16(),
            matched_route: parts.extensions.get::<MatchedRoute>().cloned(),
            headers: parts.headers,
            body,
        }
    }

    /// The first value of the header `name`.
    pub fn header(&self, name: &str) -> Option<&str> {
        let value = self.headers.get(name)?;
        Some(value.to_str().unwrap())
    }

    pub fn bytes(&self) -> &[u8] {
        &self.body
    }

    /// The body as JSON; the test fails when it is not.
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|error| {
            let body = String::from_utf8_lossy(&self.body);
            panic!("the body is not JSON ({error}): {body}")
        })
    }

    /// `error.code` of an error envelope.
    pub fn error_code(&self) -> Option<String> {
        let body: Value = serde_json::from_slice(&self.body).ok()?;
        Some(body.get("error")?.get("code")?.as_str()?.to_owned())
    }

    /// The route that served the request; `None` when a fallback answered, and on an answer
    /// that came over a socket.
    pub fn matched_route(&self) -> Option<&MatchedRoute> {
        self.matched_route.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::openapi::COMMON_ERROR_CODES;

    /// Where the realtime gateway's route is served.
    const DOOR: &str = "/api/v1/realtime";

    fn keys(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|&key| key.to_owned()).collect()
    }

    /// What the document of an app says when the realtime route at `DOOR`, which lists
    /// `FIXTURE_LIMITED` among its codes, is its only route.
    fn realtime_alone() -> Documented {
        Documented {
            operations: BTreeMap::new(),
            common_codes: keys(COMMON_ERROR_CODES),
            realtime: Some(RealtimeRoute {
                path: DOOR.to_owned(),
                codes: keys(&["FIXTURE_LIMITED"]),
            }),
        }
    }

    /// The realtime route, serving a request of `method`.
    fn served_by(method: Method) -> MatchedRoute {
        MatchedRoute {
            method,
            template: DOOR.to_owned(),
        }
    }

    /// An answer of `status` with the error envelope of `code`.
    fn refusal(status: u16, code: &str) -> TestResponse {
        let (parts, ()) = axum::http::Response::builder()
            .status(status)
            .body(())
            .unwrap()
            .into_parts();
        let envelope = json!({ "success": false, "code": status, "error": { "code": code } });
        TestResponse::new(parts, Bytes::from(envelope.to_string()))
    }

    #[test]
    fn the_realtime_route_passes_the_route_guard_by_get_and_head() {
        let documented = realtime_alone();

        for method in [Method::GET, Method::HEAD] {
            documented.hold(&served_by(method), &refusal(429, "FIXTURE_LIMITED"));
        }
    }

    // Only GET and HEAD reach the route, so another method served there is a route the document
    // lacks.
    #[test]
    #[should_panic(
        expected = "POST /api/v1/realtime served the request, and the OpenAPI document has no \
                    such operation"
    )]
    fn the_realtime_route_serving_another_method_fails_the_route_guard() {
        realtime_alone().hold(&served_by(Method::POST), &refusal(429, "FIXTURE_LIMITED"));
    }

    /// What the document of an app with no route says.
    fn nothing_documented() -> Documented {
        Documented {
            operations: BTreeMap::new(),
            common_codes: keys(COMMON_ERROR_CODES),
            realtime: None,
        }
    }

    /// The door at `path`, an association file's or the webhook's, serving a request of `method`.
    fn door_served_by(method: Method, path: &str) -> MatchedRoute {
        MatchedRoute {
            method,
            template: path.to_owned(),
        }
    }

    #[test]
    fn the_association_files_pass_the_route_guard_by_get_and_head() {
        let documented = nothing_documented();
        let file = TestResponse::new(
            axum::http::Response::builder()
                .status(200)
                .body(())
                .unwrap()
                .into_parts()
                .0,
            Bytes::from_static(b"[]"),
        );

        for path in [AssociationFiles::APPLE_PATH, AssociationFiles::ANDROID_PATH] {
            for method in [Method::GET, Method::HEAD] {
                documented.hold(&door_served_by(method.clone(), path), &file);
                documented.hold(
                    &door_served_by(method, path),
                    &refusal(503, ApiError::REQUEST_TIMEOUT),
                );
            }
        }
    }

    // Only GET and HEAD reach the files, so another method served there is a route the document
    // lacks.
    #[test]
    #[should_panic(
        expected = "POST /.well-known/assetlinks.json served the request, and the OpenAPI \
                    document has no such operation"
    )]
    fn an_association_file_serving_another_method_fails_the_route_guard() {
        nothing_documented().hold(
            &door_served_by(Method::POST, AssociationFiles::ANDROID_PATH),
            &refusal(503, ApiError::REQUEST_TIMEOUT),
        );
    }

    #[test]
    #[should_panic(
        expected = "GET /.well-known/assetlinks.json answered 429 RATE_LIMITED, a code that \
                    x-common-error-codes does not list: an association file answers no code of \
                    its own"
    )]
    fn an_association_file_answering_a_code_of_its_own_fails_the_test() {
        nothing_documented().hold(
            &door_served_by(Method::GET, AssociationFiles::ANDROID_PATH),
            &refusal(429, ApiError::RATE_LIMITED),
        );
    }

    #[test]
    #[should_panic(
        expected = "GET /.well-known/apple-app-site-association answered 500 REQUEST_TIMEOUT, a \
                    common code at another status than its own"
    )]
    fn an_association_file_answering_a_common_code_at_another_status_fails_the_test() {
        nothing_documented().hold(
            &door_served_by(Method::GET, AssociationFiles::APPLE_PATH),
            &refusal(500, ApiError::REQUEST_TIMEOUT),
        );
    }

    #[test]
    #[should_panic(
        expected = "GET /api/v1/webhooks/revenuecat served the request, and the OpenAPI document \
                    has no such operation"
    )]
    fn the_webhook_serving_another_method_fails_the_route_guard() {
        nothing_documented().hold(
            &door_served_by(Method::GET, SubscriptionNotices::PATH),
            &refusal(503, "BILLING_UNAVAILABLE"),
        );
    }

    #[test]
    #[should_panic(
        expected = "POST /api/v1/webhooks/revenuecat answered 429 RATE_LIMITED, which is no answer \
                    of the webhook's"
    )]
    fn the_webhook_answering_another_code_fails_the_test() {
        let webhook = door_served_by(Method::POST, SubscriptionNotices::PATH);
        let documented = nothing_documented();
        documented.hold(&webhook, &refusal(401, "NOTICE_SIGNATURE_INVALID"));
        documented.hold(&webhook, &refusal(429, ApiError::RATE_LIMITED));
    }

    #[test]
    fn the_common_answers_are_the_common_codes_at_the_statuses_the_adapter_gives_them() {
        let common = [
            ApiError::route_not_found(),
            ApiError::method_not_allowed(),
            ApiError::malformed_request("Request body is not valid JSON"),
            ApiError::unsupported_media_type(),
            ApiError::payload_too_large(),
            ApiError::not_acceptable(),
            ApiError::internal("a handler panicked".to_owned()),
            ApiError::request_timeout("no answer within 5 seconds".to_owned()),
            ApiError::request_body_timeout(),
        ];
        let mut answers: Vec<(&str, u16)> = common
            .iter()
            .map(|error| (error.code(), error.status().as_u16()))
            .collect();
        answers.sort_unstable();
        let codes: Vec<&str> = COMMON_ANSWERS.iter().map(|&(code, _)| code).collect();

        assert_eq!(answers, COMMON_ANSWERS);
        assert_eq!(codes, COMMON_ERROR_CODES);
    }

    #[test]
    fn a_status_is_documented_as_itself_by_its_range_or_by_default() {
        assert!(documents(&keys(&["200", "409"]), 409));
        assert!(documents(&keys(&["200", "4XX"]), 409));
        assert!(documents(&keys(&["200", "default"]), 503));
        assert!(!documents(&keys(&["200", "404", "5XX"]), 409));
    }
}
