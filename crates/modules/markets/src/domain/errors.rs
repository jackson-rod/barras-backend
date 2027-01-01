//! `MarketsError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;

use barras_kernel::{AccessError, AppError, ErrorKind};
use thiserror::Error;

/// What lay behind a failure of a store or of a source, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the markets module. Its `Display` is the message for developers, which the
/// client receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes
/// what the caller sent, nor the cause of a failure.
#[derive(Debug, Error)]
pub enum MarketsError {
    /// No instrument has that id, or the one that has it was delisted and only a listed one
    /// answers.
    #[error("the instrument was not found")]
    InstrumentNotFound,
    /// The person starred as many instruments as a person may.
    #[error("the user has as many favorites as they may have")]
    FavoriteLimitReached,
    /// The person's plan does not include the range of bars asked for.
    #[error("the user's plan does not include this range")]
    PlanRequired,
    /// The day a month of the chart ends at is after tomorrow, or further back than the hours are
    /// kept. The HTTP adapter names the field.
    #[error("the day the chart ends at is out of the days it may")]
    ChartDateNotValid,
    /// Postgres or Valkey did not answer, or answered what cannot be read.
    #[error("the markets store is unavailable")]
    Unavailable(#[source] Cause),
    /// The source of the quotes and the bars did not answer, or answered what cannot be read.
    #[error("the source of the market data failed")]
    SourceFailed(#[source] Cause),
}

// The codes as constants too, for the routes that list them.
impl MarketsError {
    pub const INSTRUMENT_NOT_FOUND: &'static str = "INSTRUMENT_NOT_FOUND";
    pub const FAVORITE_LIMIT_REACHED: &'static str = "FAVORITE_LIMIT_REACHED";
    /// The kernel's, so that the app's paywall answers it as the bearer guard's.
    pub const PLAN_REQUIRED: &'static str = AccessError::PLAN_REQUIRED;
    /// The code of a request that breaks a rule, since this is a rule of its query that needs the
    /// clock.
    pub const CHART_DATE_NOT_VALID: &'static str = "VALIDATION_FAILED";
    pub const UNAVAILABLE: &'static str = "MARKETS_UNAVAILABLE";
    pub const SOURCE_FAILED: &'static str = "MARKET_SOURCE_FAILED";
}

impl AppError for MarketsError {
    fn code(&self) -> &'static str {
        match self {
            Self::InstrumentNotFound => Self::INSTRUMENT_NOT_FOUND,
            Self::FavoriteLimitReached => Self::FAVORITE_LIMIT_REACHED,
            Self::PlanRequired => Self::PLAN_REQUIRED,
            Self::ChartDateNotValid => Self::CHART_DATE_NOT_VALID,
            Self::Unavailable(_) => Self::UNAVAILABLE,
            Self::SourceFailed(_) => Self::SOURCE_FAILED,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::InstrumentNotFound => ErrorKind::NotFound,
            Self::FavoriteLimitReached => ErrorKind::Conflict,
            Self::PlanRequired => ErrorKind::Forbidden,
            Self::ChartDateNotValid => ErrorKind::Validation,
            Self::Unavailable(_) | Self::SourceFailed(_) => ErrorKind::Unavailable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_error() -> [(MarketsError, &'static str, ErrorKind); 6] {
        [
            (
                MarketsError::InstrumentNotFound,
                "INSTRUMENT_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                MarketsError::FavoriteLimitReached,
                "FAVORITE_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                MarketsError::PlanRequired,
                "PLAN_REQUIRED",
                ErrorKind::Forbidden,
            ),
            (
                MarketsError::ChartDateNotValid,
                "VALIDATION_FAILED",
                ErrorKind::Validation,
            ),
            (
                MarketsError::Unavailable("postgres did not answer".into()),
                "MARKETS_UNAVAILABLE",
                ErrorKind::Unavailable,
            ),
            (
                MarketsError::SourceFailed("the source did not answer".into()),
                "MARKET_SOURCE_FAILED",
                ErrorKind::Unavailable,
            ),
        ]
    }

    #[test]
    fn each_error_has_its_code_its_kind_and_a_message() {
        for (error, code, kind) in every_error() {
            assert_eq!((error.code(), error.kind()), (code, kind));
            assert!(!error.to_string().is_empty(), "{code} has no message");
        }
    }

    #[test]
    fn a_failure_keeps_its_cause_as_its_source_and_out_of_its_message() {
        for error in [
            MarketsError::Unavailable("postgres did not answer".into()),
            MarketsError::SourceFailed("the source did not answer".into()),
        ] {
            assert!(!error.to_string().contains("did not answer"));
            let source = error.source().map(ToString::to_string);
            assert!(source.is_some_and(|text| text.ends_with("did not answer")));
        }
    }
}
