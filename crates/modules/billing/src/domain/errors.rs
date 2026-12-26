//! `BillingError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;
use std::time::Duration;

use barras_kernel::{AppError, ErrorKind};
use thiserror::Error;

/// What lay behind a failure of a store or a service, for the logs alone. It never holds the
/// random id of a customer (BAR-54 plan R8c).
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the billing module. Its `Display` is the message for developers, which the
/// client receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes
/// what the caller sent, nor the cause of a failure.
#[derive(Debug, Error)]
pub enum BillingError {
    /// Postgres, Valkey or RevenueCat did not answer, or not in time; RevenueCat's answer cannot
    /// be believed; or billing is off, without its configuration.
    #[error("billing is unavailable")]
    Unavailable(#[source] Cause),
    /// The person asked for more readings than the limit allows until `retry_after` has passed.
    #[error("too many requests")]
    RateLimited { retry_after: Duration },
    /// A notice whose signature is missing, wrong or too old: one answer for the three, so that
    /// it tells a forger nothing.
    #[error("the signature of the notice is not valid")]
    NoticeRefused,
}

// The codes as constants too, for the routes that list them.
impl BillingError {
    pub const UNAVAILABLE: &'static str = "BILLING_UNAVAILABLE";
    pub const RATE_LIMITED: &'static str = "RATE_LIMITED";
    pub const NOTICE_SIGNATURE_INVALID: &'static str = "NOTICE_SIGNATURE_INVALID";
}

impl AppError for BillingError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => Self::UNAVAILABLE,
            Self::RateLimited { .. } => Self::RATE_LIMITED,
            Self::NoticeRefused => Self::NOTICE_SIGNATURE_INVALID,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::Unavailable(_) => ErrorKind::Unavailable,
            Self::RateLimited { .. } => ErrorKind::RateLimited,
            Self::NoticeRefused => ErrorKind::Unauthenticated,
        }
    }

    fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after } => Some(*retry_after),
            Self::Unavailable(_) | Self::NoticeRefused => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_has_its_code_its_kind_and_when_to_come_back() {
        let wait = Duration::from_secs(60);
        let cases = [
            (
                BillingError::Unavailable("postgres did not answer".into()),
                "BILLING_UNAVAILABLE",
                ErrorKind::Unavailable,
                None,
            ),
            (
                BillingError::RateLimited { retry_after: wait },
                "RATE_LIMITED",
                ErrorKind::RateLimited,
                Some(wait),
            ),
            (
                BillingError::NoticeRefused,
                "NOTICE_SIGNATURE_INVALID",
                ErrorKind::Unauthenticated,
                None,
            ),
        ];

        for (error, code, kind, retry_after) in cases {
            assert_eq!(error.code(), code);
            assert_eq!(error.kind(), kind, "{code}");
            assert_eq!(error.retry_after(), retry_after, "{code}");
        }
    }

    #[test]
    fn an_unavailable_error_keeps_its_cause_out_of_its_message() {
        let error = BillingError::Unavailable("postgres did not answer".into());

        assert_eq!(error.to_string(), "billing is unavailable");
        assert_eq!(
            error.source().map(ToString::to_string).as_deref(),
            Some("postgres did not answer")
        );
    }
}
