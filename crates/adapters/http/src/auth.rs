//! The access token of a request: the guard the router puts in front of every route that is
//! not public, which checks the token, then the route's permission, then its plan feature; and
//! [`SignedIn`], which hands the handler of such a route the principal the guard accepted. The
//! token is read from `Authorization: Bearer` alone, and never logged, echoed or kept.

use std::sync::Arc;

use axum::extract::{FromRequestParts, Request, State};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use barras_kernel::{AccessTokenVerifier, AuthError, Clock, Principal};

use crate::error::ApiError;
use crate::person_limits::PersonLimits;
use crate::router::Access;

/// Verifies the access token of a request at the time its clock gives, and keeps what each person
/// may ask of the node. The app puts it in every request's extensions, where the guard finds it.
#[derive(Clone)]
pub(crate) struct Authenticator {
    verifier: Arc<dyn AccessTokenVerifier>,
    clock: Arc<dyn Clock>,
    limits: Arc<PersonLimits>,
}

impl Authenticator {
    pub(crate) fn new(verifier: Arc<dyn AccessTokenVerifier>, clock: Arc<dyn Clock>) -> Self {
        Self {
            verifier,
            clock,
            limits: Arc::new(PersonLimits::new()),
        }
    }

    /// The principal of the request's token, when the token is accepted and `access` lets it
    /// in. Both are judged at one reading of the clock, so that a token and a plan that end at
    /// the same instant are never judged on either side of it.
    fn authenticate(&self, headers: &HeaderMap, access: Access) -> Result<Principal, ApiError> {
        let token = bearer_token(headers).ok_or(AuthError::Invalid)?;
        let now = self.clock.now();
        let principal = self.verifier.verify(token, now)?;
        access.permits(&principal, now)?;
        Ok(principal)
    }
}

/// The principal the guard verified, which [`SignedIn`] hands to the route's handler.
#[derive(Clone, Copy)]
struct Verified(Principal);

/// The token of the one `Authorization` header, when it says `Bearer` in any case, then one or
/// more spaces, then the token. Two headers are refused: which of them would be the caller's?
fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let (scheme, token) = value.to_str().ok()?.split_once(' ')?;
    let token = token.trim_start_matches(' ');
    (scheme.eq_ignore_ascii_case("Bearer") && !token.is_empty()).then_some(token)
}

/// The principal of the request's token, verified by the app's authenticator and let in by
/// `access`, with the limits they are held to. A request served without one is a mistake of the
/// app, never the caller's, so it answers 500 rather than let the request in.
fn authenticate(
    extensions: &Extensions,
    headers: &HeaderMap,
    access: Access,
) -> Result<(Principal, Arc<PersonLimits>), ApiError> {
    let authenticator = extensions.get::<Authenticator>().ok_or_else(|| {
        ApiError::internal("a request needs a token, but the app has no authentication".into())
    })?;
    let principal = authenticator.authenticate(headers, access)?;
    Ok((principal, Arc::clone(&authenticator.limits)))
}

/// Answers before the handler runs, its body unread: 401 unless the request carries an accepted
/// token, then 403 unless the token's role grants the route's permission and its plan includes
/// the route's feature, then 429 past what the person may ask of the node (ADR-0062). The
/// request keeps its turn until the handler answered.
pub(crate) async fn guard(
    State(access): State<Access>,
    mut request: Request,
    next: Next,
) -> Response {
    let admitted = authenticate(request.extensions(), request.headers(), access);
    let (principal, limits) = match admitted {
        Ok(admitted) => admitted,
        Err(refused) => return refused.into_response(),
    };
    let turn = match limits.enter(principal.user_id, request.method()).await {
        Ok(turn) => turn,
        Err(refused) => return ApiError::from(refused).into_response(),
    };
    request.extensions_mut().insert(Verified(principal));
    let answer = next.run(request).await;
    turn.answered();
    answer
}

/// The principal the guard of a signed-in route verified, for its handler. On any other route
/// there is none: a handler that takes it there is a mistake of the app, which answers 500
/// without reading the token, so that no handler gets a user whom no permission let in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignedIn(pub Principal);

impl<S: Send + Sync> FromRequestParts<S> for SignedIn {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, ApiError> {
        let Verified(principal) = parts.extensions.get::<Verified>().ok_or_else(|| {
            ApiError::internal("a handler takes SignedIn on a route that is not signed in".into())
        })?;
        Ok(Self(*principal))
    }
}
