//! The door of RevenueCat's notices (BAR-53 spec §3.4; BAR-54 plan R8, R9).

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::header::WWW_AUTHENTICATE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use barras_billing::application::{HandleNotice, HandleNoticeInput};
use barras_billing::domain::errors::BillingError;
use barras_billing::domain::external_text::{NoticeId, NoticeKind};
use barras_billing::domain::notice::{NamedIn, Notice};
use serde::Deserialize;

use crate::envelope::{ApiSuccess, NoData};
use crate::error::ApiError;

/// The longest notice read, in bytes. One that names a few people takes some 2 KB.
const MAX_BYTES: usize = 256 * 1024;

const SIGNATURE: &str = "x-revenuecat-webhook-signature";

/// The webhook to which RevenueCat posts that something changed, over its use case.
pub struct SubscriptionNotices(Arc<HandleNotice>);

impl SubscriptionNotices {
    /// Where RevenueCat posts them.
    pub const PATH: &str = "/api/v1/webhooks/revenuecat";

    /// The codes of its own that the door answers, each with its status.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) const CODES: [(&str, u16); 2] = [
        (BillingError::NOTICE_SIGNATURE_INVALID, 401),
        (BillingError::UNAVAILABLE, 503),
    ];

    pub fn new(handle: HandleNotice) -> Self {
        Self(Arc::new(handle))
    }

    /// The route, which POST alone reaches.
    pub(crate) fn router(self) -> Router {
        Router::new().route(
            Self::PATH,
            post(take_notice)
                .layer(DefaultBodyLimit::max(MAX_BYTES))
                .with_state(self.0),
        )
    }
}

/// Hands the use case the bytes as they came, since they are what is signed. Whatever their
/// `Content-Type` says, only the signature tells whose they are.
async fn take_notice(
    State(handle): State<Arc<HandleNotice>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match body {
        Ok(body) => body,
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return ApiError::payload_too_large().into_response();
        }
        Err(_) => {
            return ApiError::malformed_request("Request body could not be read").into_response();
        }
    };
    let input = HandleNoticeInput {
        body: &body,
        signature: signature_of(&headers),
        read: &read_notice,
    };
    match handle.execute(input).await {
        Ok(()) => ApiSuccess::ok("Notice handled", NoData).into_response(),
        Err(error) => without_challenge(ApiError::from(error).into_response()),
    }
}

/// The one signature of the request; none when it has two, of which either could be the forged one.
fn signature_of(headers: &HeaderMap) -> Option<&str> {
    let mut given = headers.get_all(SIGNATURE).iter();
    let signature = given.next()?.to_str().ok()?;
    given.next().is_none().then_some(signature)
}

/// `response` with no `WWW-Authenticate`: a bearer token opens nothing here.
fn without_challenge(mut response: Response) -> Response {
    response.headers_mut().remove(WWW_AUTHENTICATE);
    response
}

/// A notice as RevenueCat writes it, of which only this is read. No `Debug`: it names people.
#[derive(Deserialize)]
struct Envelope {
    event: Event,
}

#[derive(Deserialize)]
struct Event {
    id: String,
    r#type: String,
    app_user_id: Option<String>,
    original_app_user_id: Option<String>,
    aliases: Option<Vec<String>>,
    transferred_from: Option<Vec<String>>,
    transferred_to: Option<Vec<String>>,
}

/// The notice in `body`. A failure quotes nothing of it, unlike serde's.
fn read_notice(body: &[u8]) -> Result<Notice, BillingError> {
    let unreadable = || BillingError::Unavailable("a signed notice cannot be read".into());
    let Envelope { event } = serde_json::from_slice(body).map_err(|_| unreadable())?;
    let id = NoticeId::parse(&event.id).map_err(|_| unreadable())?;
    let kind = NoticeKind::parse(&event.r#type).map_err(|_| unreadable())?;
    let named_in = NamedIn {
        app_user_id: event.app_user_id.as_deref(),
        original_app_user_id: event.original_app_user_id.as_deref(),
        aliases: event.aliases.as_deref().unwrap_or_default(),
        transferred_from: event.transferred_from.as_deref().unwrap_or_default(),
        transferred_to: event.transferred_to.as_deref().unwrap_or_default(),
    };
    Ok(Notice::new(id, kind, named_in))
}
