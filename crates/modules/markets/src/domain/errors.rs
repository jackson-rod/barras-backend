//! `MarketsError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;

use barras_kernel::claim::ClaimError;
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
    /// The person has no list of that id.
    #[error("the list was not found")]
    WatchlistNotFound,
    /// The person has as many lists as a person may, or deleted too many records of late.
    #[error("the user has as many lists as they may have")]
    WatchlistLimitReached,
    /// The person has no price alert of that id.
    #[error("the price alert was not found")]
    AlertNotFound,
    /// The person has as many alerts waiting as a person may, or as many in all, or deleted too many
    /// records of late.
    #[error("the user has as many price alerts as they may have")]
    AlertLimitReached,
    /// The instrument is at the price of the alert already, so nothing says which way it would reach
    /// it.
    #[error("the instrument is at that price already")]
    AlertAlreadyReached,
    /// The instrument has no live price: it was delisted, or no source of ours prices it.
    #[error("the instrument has no live price to be told about")]
    AlertNotAvailable,
    /// The id a record was sent with is no UUID version 7, or was made too long ago or too far
    /// ahead to be a new one. The HTTP adapter names the field.
    #[error("{}", ClaimError::IdNotValid)]
    RecordIdNotValid,
    /// The id a record was sent with holds other content of the person's, or is another person's:
    /// one answer for both, which never tells whose it is.
    #[error("{}", ClaimError::Taken)]
    RecordIdTaken,
    /// The person deleted the record that was made under that id.
    #[error("{}", ClaimError::Deleted)]
    RecordDeleted,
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
    pub const WATCHLIST_NOT_FOUND: &'static str = "WATCHLIST_NOT_FOUND";
    pub const WATCHLIST_LIMIT_REACHED: &'static str = "WATCHLIST_LIMIT_REACHED";
    pub const ALERT_NOT_FOUND: &'static str = "ALERT_NOT_FOUND";
    pub const ALERT_LIMIT_REACHED: &'static str = "ALERT_LIMIT_REACHED";
    pub const ALERT_ALREADY_REACHED: &'static str = "ALERT_ALREADY_REACHED";
    pub const ALERT_NOT_AVAILABLE: &'static str = "ALERT_NOT_AVAILABLE";
    /// Capital's, as are the other two of an id, so that the app reads one code for one rule.
    pub const RECORD_ID_NOT_VALID: &'static str = "VALIDATION_FAILED";
    pub const RECORD_ID_TAKEN: &'static str = "RECORD_ID_TAKEN";
    pub const RECORD_DELETED: &'static str = "RECORD_DELETED";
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
            Self::WatchlistNotFound => Self::WATCHLIST_NOT_FOUND,
            Self::WatchlistLimitReached => Self::WATCHLIST_LIMIT_REACHED,
            Self::AlertNotFound => Self::ALERT_NOT_FOUND,
            Self::AlertLimitReached => Self::ALERT_LIMIT_REACHED,
            Self::AlertAlreadyReached => Self::ALERT_ALREADY_REACHED,
            Self::AlertNotAvailable => Self::ALERT_NOT_AVAILABLE,
            Self::RecordIdNotValid => Self::RECORD_ID_NOT_VALID,
            Self::RecordIdTaken => Self::RECORD_ID_TAKEN,
            Self::RecordDeleted => Self::RECORD_DELETED,
            Self::PlanRequired => Self::PLAN_REQUIRED,
            Self::ChartDateNotValid => Self::CHART_DATE_NOT_VALID,
            Self::Unavailable(_) => Self::UNAVAILABLE,
            Self::SourceFailed(_) => Self::SOURCE_FAILED,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::InstrumentNotFound | Self::WatchlistNotFound | Self::AlertNotFound => {
                ErrorKind::NotFound
            }
            Self::FavoriteLimitReached
            | Self::WatchlistLimitReached
            | Self::AlertLimitReached
            | Self::AlertAlreadyReached
            | Self::AlertNotAvailable
            | Self::RecordIdTaken
            | Self::RecordDeleted => ErrorKind::Conflict,
            Self::PlanRequired => ErrorKind::Forbidden,
            Self::ChartDateNotValid | Self::RecordIdNotValid => ErrorKind::Validation,
            Self::Unavailable(_) | Self::SourceFailed(_) => ErrorKind::Unavailable,
        }
    }
}

impl From<ClaimError> for MarketsError {
    fn from(error: ClaimError) -> Self {
        match error {
            ClaimError::IdNotValid => Self::RecordIdNotValid,
            ClaimError::Taken => Self::RecordIdTaken,
            ClaimError::Deleted => Self::RecordDeleted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_error() -> [(MarketsError, &'static str, ErrorKind); 15] {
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
                MarketsError::WatchlistNotFound,
                "WATCHLIST_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                MarketsError::WatchlistLimitReached,
                "WATCHLIST_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                MarketsError::AlertNotFound,
                "ALERT_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                MarketsError::AlertLimitReached,
                "ALERT_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                MarketsError::AlertAlreadyReached,
                "ALERT_ALREADY_REACHED",
                ErrorKind::Conflict,
            ),
            (
                MarketsError::AlertNotAvailable,
                "ALERT_NOT_AVAILABLE",
                ErrorKind::Conflict,
            ),
            (
                MarketsError::from(ClaimError::IdNotValid),
                "VALIDATION_FAILED",
                ErrorKind::Validation,
            ),
            (
                MarketsError::from(ClaimError::Taken),
                "RECORD_ID_TAKEN",
                ErrorKind::Conflict,
            ),
            (
                MarketsError::from(ClaimError::Deleted),
                "RECORD_DELETED",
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
