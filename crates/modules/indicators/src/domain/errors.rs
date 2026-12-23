//! `IndicatorsError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;

use barras_kernel::{AccessError, AppError, ErrorKind};
use thiserror::Error;

use super::trm::LeftOutPeriod;

/// What lay behind a failure of the store or of a source, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the indicators module. Every one but `PlanRequired` is of the kind `Unavailable`:
/// it stops a job's run, which is tried again, or a route's read. Its `Display` never quotes the
/// cause of a failure.
#[derive(Debug, Error)]
pub enum IndicatorsError {
    /// The person's plan does not include the months past the newest ones.
    #[error("the user's plan does not include these months")]
    PlanRequired,
    /// Postgres did not answer, or answered a row the module cannot read.
    #[error("the indicators store is unavailable")]
    Unavailable(#[source] Cause),
    /// No valid TRM period covers the Bogotá day of the run. It carries the periods left out, in
    /// the order given, so that the job logs them before it fails; its message names none.
    #[error("no valid TRM period covers the day of the run")]
    TrmNotPublished { left_out: Vec<LeftOutPeriod> },
    /// The pairs' run found no USD rate on its own day to cross through.
    #[error("there is no TRM on the day of the pairs")]
    TrmMissing,
    /// The pairs' document is more than 36 hours older than the run.
    #[error("the pairs' document is too old")]
    PairsStale,
    /// The pairs' document is dated more than 5 minutes after the run.
    #[error("the pairs' document is dated after the run")]
    PairsDatedAhead,
    /// The source of a series did not answer, or none of what it answered makes a month of it.
    #[error("the source of the official figures failed")]
    SeriesFailed(#[source] Cause),
    /// The source of the bank rates did not answer, or none of what it answered makes a rate.
    #[error("the source of the bank rates failed")]
    BankRatesFailed(#[source] Cause),
}

// The codes as constants too, for the jobs that record them and the routes that list them.
impl IndicatorsError {
    /// The kernel's, so that the app's paywall answers it as the bearer guard's.
    pub const PLAN_REQUIRED: &'static str = AccessError::PLAN_REQUIRED;
    pub const UNAVAILABLE: &'static str = "INDICATORS_UNAVAILABLE";
    pub const TRM_NOT_PUBLISHED: &'static str = "TRM_NOT_PUBLISHED";
    pub const TRM_MISSING: &'static str = "TRM_MISSING";
    pub const PAIRS_STALE: &'static str = "PAIRS_STALE";
    pub const PAIRS_DATED_AHEAD: &'static str = "PAIRS_DATED_AHEAD";
    pub const SERIES_FAILED: &'static str = "INDICATORS_FAILED";
    pub const BANK_RATES_FAILED: &'static str = "BANK_RATES_FAILED";
}

impl AppError for IndicatorsError {
    fn code(&self) -> &'static str {
        match self {
            Self::PlanRequired => Self::PLAN_REQUIRED,
            Self::Unavailable(_) => Self::UNAVAILABLE,
            Self::TrmNotPublished { .. } => Self::TRM_NOT_PUBLISHED,
            Self::TrmMissing => Self::TRM_MISSING,
            Self::PairsStale => Self::PAIRS_STALE,
            Self::PairsDatedAhead => Self::PAIRS_DATED_AHEAD,
            Self::SeriesFailed(_) => Self::SERIES_FAILED,
            Self::BankRatesFailed(_) => Self::BANK_RATES_FAILED,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::PlanRequired => ErrorKind::Forbidden,
            Self::Unavailable(_)
            | Self::TrmNotPublished { .. }
            | Self::TrmMissing
            | Self::PairsStale
            | Self::PairsDatedAhead
            | Self::SeriesFailed(_)
            | Self::BankRatesFailed(_) => ErrorKind::Unavailable,
        }
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::left_out::LeftOut;

    fn every_outage() -> [(IndicatorsError, &'static str); 7] {
        [
            (
                IndicatorsError::Unavailable("postgres did not answer".into()),
                "INDICATORS_UNAVAILABLE",
            ),
            (
                IndicatorsError::TrmNotPublished { left_out: vec![] },
                "TRM_NOT_PUBLISHED",
            ),
            (IndicatorsError::TrmMissing, "TRM_MISSING"),
            (IndicatorsError::PairsStale, "PAIRS_STALE"),
            (IndicatorsError::PairsDatedAhead, "PAIRS_DATED_AHEAD"),
            (
                IndicatorsError::SeriesFailed("the source did not answer".into()),
                "INDICATORS_FAILED",
            ),
            (
                IndicatorsError::BankRatesFailed("the source did not answer".into()),
                "BANK_RATES_FAILED",
            ),
        ]
    }

    #[test]
    fn each_error_has_its_code_its_kind_and_a_message() {
        let outages = every_outage().map(|(error, code)| (error, code, ErrorKind::Unavailable));
        let refused = (
            IndicatorsError::PlanRequired,
            "PLAN_REQUIRED",
            ErrorKind::Forbidden,
        );
        for (error, code, kind) in outages.into_iter().chain([refused]) {
            assert_eq!((error.code(), error.kind()), (code, kind));
            assert!(!error.to_string().is_empty(), "{code} has no message");
        }
    }

    #[test]
    fn trm_not_published_names_none_of_the_periods_it_carries() {
        let left_out = vec![LeftOutPeriod {
            first_day: date!(2026 - 12 - 18),
            reason: LeftOut::RateNotValid,
        }];
        let with = IndicatorsError::TrmNotPublished { left_out };
        let without = IndicatorsError::TrmNotPublished { left_out: vec![] };
        assert_eq!(with.to_string(), without.to_string());
    }

    #[test]
    fn a_failure_keeps_its_cause_as_its_source_and_out_of_its_message() {
        let error = IndicatorsError::Unavailable("postgres did not answer".into());
        assert!(!error.to_string().contains("did not answer"));
        let source = error.source().map(ToString::to_string);
        assert!(source.is_some_and(|text| text.ends_with("did not answer")));
    }
}
