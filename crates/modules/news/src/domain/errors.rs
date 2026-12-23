//! `NewsError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;

use barras_kernel::{AccessError, AppError, ErrorKind};
use thiserror::Error;

/// What lay behind a failure of the store or of the feed, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the news module. Its `Display` is the message for developers, which the client
/// receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes what the
/// caller sent, nor the cause of a failure.
#[derive(Debug, Error)]
pub enum NewsError {
    /// The person's plan does not include the headlines past the newest ones.
    #[error("the user's plan does not include these headlines")]
    PlanRequired,
    /// Postgres did not answer, or answered what cannot be read.
    #[error("the news store is unavailable")]
    Unavailable(#[source] Cause),
    /// The feed did not answer, or none of what it answered makes a headline.
    #[error("the feed of the headlines failed")]
    FeedFailed(#[source] Cause),
}

// The codes as constants too, for the routes that list them.
impl NewsError {
    /// The kernel's, so that the app's paywall answers it as the bearer guard's.
    pub const PLAN_REQUIRED: &'static str = AccessError::PLAN_REQUIRED;
    pub const UNAVAILABLE: &'static str = "NEWS_UNAVAILABLE";
    pub const FEED_FAILED: &'static str = "NEWS_FEED_FAILED";
}

impl AppError for NewsError {
    fn code(&self) -> &'static str {
        match self {
            Self::PlanRequired => Self::PLAN_REQUIRED,
            Self::Unavailable(_) => Self::UNAVAILABLE,
            Self::FeedFailed(_) => Self::FEED_FAILED,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::PlanRequired => ErrorKind::Forbidden,
            Self::Unavailable(_) | Self::FeedFailed(_) => ErrorKind::Unavailable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_has_its_code_its_kind_and_a_message() {
        for (error, code, kind) in [
            (
                NewsError::PlanRequired,
                "PLAN_REQUIRED",
                ErrorKind::Forbidden,
            ),
            (
                NewsError::Unavailable("postgres did not answer".into()),
                "NEWS_UNAVAILABLE",
                ErrorKind::Unavailable,
            ),
            (
                NewsError::FeedFailed("the feed did not answer".into()),
                "NEWS_FEED_FAILED",
                ErrorKind::Unavailable,
            ),
        ] {
            assert_eq!((error.code(), error.kind()), (code, kind));
            assert!(!error.to_string().is_empty(), "{code} has no message");
        }
    }

    #[test]
    fn a_failure_keeps_its_cause_as_its_source_and_out_of_its_message() {
        for error in [
            NewsError::Unavailable("postgres did not answer".into()),
            NewsError::FeedFailed("the feed did not answer".into()),
        ] {
            assert!(!error.to_string().contains("did not answer"));
            let source = error.source().map(ToString::to_string);
            assert!(source.is_some_and(|text| text.ends_with("did not answer")));
        }
    }
}
