//! The ids of a request's path, read in the one spelling every id prints (BAR-23 plan R2, S6).

use axum::extract::rejection::RawPathParamsRejection;
use axum::extract::{FromRequestParts, RawPathParams};
use axum::http::request::Parts;
use barras_kernel::parse_uuid;
use uuid::Uuid;

use crate::error::ApiError;

/// The `N` ids of the path, in the order its route template names them. A handler takes its
/// path's ids with it, never with axum's `Path`, whose rejection is not an envelope.
///
/// A segment is an id only in the form every id prints, a UUID in lower case with its hyphens
/// (the kernel's `parse_uuid`). Any other segment, or one that is not UTF-8 once decoded, answers
/// 404 `ROUTE_NOT_FOUND`, as a path that names nothing does, so the answer quotes nothing the
/// caller sent. A route template with another count of parameters than `N`, or a request that
/// no route matched, is a mistake of the app, not of the caller: it answers 500, as `SignedIn` on
/// a route that is not signed in does, so that the mistake is logged rather than read as a 404.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathIds<const N: usize>(pub [Uuid; N]);

impl<const N: usize, S> FromRequestParts<S> for PathIds<N>
where
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let params = RawPathParams::from_request_parts(parts, state)
            .await
            .map_err(|rejection| match rejection {
                RawPathParamsRejection::InvalidUtf8InPathParam(_) => ApiError::route_not_found(),
                _ => ApiError::internal(
                    "a handler takes PathIds on a request no route matched".into(),
                ),
            })?;
        let ids: Vec<Uuid> = params
            .iter()
            .map(|(_, segment)| parse_uuid(segment))
            .collect::<Result<_, _>>()
            .map_err(|_| ApiError::route_not_found())?;
        ids.try_into().map(Self).map_err(|ids: Vec<Uuid>| {
            ApiError::internal(format!(
                "a handler takes {N} PathIds on a route template with {}",
                ids.len()
            ))
        })
    }
}
