//! `IndicatorsError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;

use barras_kernel::{AppError, ErrorKind};
use thiserror::Error;

/// What lay behind a failure of the store, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the indicators module. Every one is of the kind `Unavailable`: the module's
/// failures stop a job's run, which is tried again, and none reaches a route in BAR-21. Its
/// `Display` never quotes the cause of a failure.
#[derive(Debug, Error)]
pub enum IndicatorsError {
    /// Postgres did not answer, or answered a row the module cannot read.
    #[error("the indicators store is unavailable")]
    Unavailable(#[source] Cause),
    /// No valid TRM period covers the Bogotá day of the run.
    #[error("no valid TRM period covers the day of the run")]
    TrmNotPublished,
    /// The pairs' run found no USD rate on its own day to cross through.
    #[error("there is no TRM on the day of the pairs")]
    TrmMissing,
    /// The pairs' document is more than 36 hours older than the run.
    #[error("the pairs' document is too old")]
    PairsStale,
}

// The codes as constants too, for the jobs that record them.
impl IndicatorsError {
    pub const UNAVAILABLE: &'static str = "INDICATORS_UNAVAILABLE";
    pub const TRM_NOT_PUBLISHED: &'static str = "TRM_NOT_PUBLISHED";
    pub const TRM_MISSING: &'static str = "TRM_MISSING";
    pub const PAIRS_STALE: &'static str = "PAIRS_STALE";
}

impl AppError for IndicatorsError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => Self::UNAVAILABLE,
            Self::TrmNotPublished => Self::TRM_NOT_PUBLISHED,
            Self::TrmMissing => Self::TRM_MISSING,
            Self::PairsStale => Self::PAIRS_STALE,
        }
    }

    fn kind(&self) -> ErrorKind {
        ErrorKind::Unavailable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_error() -> [(IndicatorsError, &'static str); 4] {
        [
            (
                IndicatorsError::Unavailable("postgres did not answer".into()),
                "INDICATORS_UNAVAILABLE",
            ),
            (IndicatorsError::TrmNotPublished, "TRM_NOT_PUBLISHED"),
            (IndicatorsError::TrmMissing, "TRM_MISSING"),
            (IndicatorsError::PairsStale, "PAIRS_STALE"),
        ]
    }

    #[test]
    fn each_error_has_its_code_the_kind_unavailable_and_a_message() {
        for (error, code) in every_error() {
            assert_eq!((error.code(), error.kind()), (code, ErrorKind::Unavailable));
            assert!(!error.to_string().is_empty(), "{code} has no message");
        }
    }

    #[test]
    fn a_failure_keeps_its_cause_as_its_source_and_out_of_its_message() {
        let error = IndicatorsError::Unavailable("postgres did not answer".into());
        assert!(!error.to_string().contains("did not answer"));
        let source = error.source().map(ToString::to_string);
        assert!(source.is_some_and(|text| text.ends_with("did not answer")));
    }
}
