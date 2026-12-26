//! `GoalsError`: one variant per failure case of the module, each with a stable code (BAR-50 spec
//! §3.9).

use std::error::Error as StdError;

use barras_kernel::claim::ClaimError;
use barras_kernel::{AppError, ErrorKind, FigureTooLarge, KernelError};
use thiserror::Error;

/// What lay behind a failure of a port, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// Which ids of a move cannot be new ones: the `take_back`'s, the `add`'s, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedIds {
    From,
    To,
    Both,
}

/// A failure of the goals module. Its `Display` is the message for developers, which the client
/// receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes what the
/// caller sent, nor the cause of a failure.
#[derive(Debug, Error)]
pub enum GoalsError {
    /// The person has no goal with that id. Another person's answers the same.
    #[error("the goal does not exist")]
    GoalNotFound,
    /// The goal is closed for good: it takes no edit and no contribution.
    #[error("the goal is closed")]
    GoalClosed,
    /// The goal was achieved, so it takes no more money.
    #[error("the goal is achieved")]
    GoalAchieved,
    /// A new date is not after the person's current day.
    #[error("a goal's date is after today")]
    GoalDateNotValid,
    /// One more goal, or one more active goal, would pass what a person may have.
    #[error("the person has as many goals as they may")]
    GoalLimitReached,
    /// The goal has no contribution with that id.
    #[error("the contribution does not exist")]
    ContributionNotFound,
    /// The contribution is dated in the future or before 1900.
    #[error("a contribution's date is neither in the future nor before 1900")]
    ContributionDateNotValid,
    /// The person keeps, or deleted lately, as many contributions as they may.
    #[error("the person has as many contributions as they may")]
    ContributionLimitReached,
    /// The place is not one of the person's, or is archived and would receive money.
    #[error("the place that holds the money does not exist")]
    PlaceNotFound,
    /// The place is a credit card.
    #[error("a credit card holds no money for a goal")]
    PlaceNotAllowed,
    /// The goal has less in the place than the write takes from it, in one currency or in both.
    #[error("the goal does not have that money there")]
    MoneyNotThere,
    /// The goal would have more than an amount holds.
    #[error("the goal would have more money than an amount holds")]
    MoneyOutOfRange,
    #[error("the goal's money is in as many places as it may be")]
    PlaceLimitReached,
    /// What the money is in the place's currency is missing, or is written when the place's
    /// currency is the goal's.
    #[error("the converted amount is written between two currencies, and only then")]
    ConvertedAmountNotValid,
    /// The id a record was sent with is no UUID version 7, or was made too long ago or too far
    /// ahead to be a new one. The HTTP adapter names the field.
    #[error("{}", ClaimError::IdNotValid)]
    RecordIdNotValid,
    /// The same of a move, which is sent with two ids: which of them.
    #[error("{}", ClaimError::IdNotValid)]
    MoveIdNotValid(RefusedIds),
    /// The id a record was sent with holds other content of the person's, or is another person's:
    /// one answer for both, which never tells whose it is.
    #[error("{}", ClaimError::Taken)]
    RecordIdTaken,
    /// The person deleted the record that was made under that id.
    #[error("{}", ClaimError::Deleted)]
    RecordDeleted,
    /// The store did not answer, or what a goal is measured against did not.
    #[error("the goals are unavailable")]
    Unavailable(#[source] Cause),
}

// The codes as constants too, for the routes that list them.
impl GoalsError {
    pub const GOAL_NOT_FOUND: &'static str = "GOAL_NOT_FOUND";
    pub const GOAL_CLOSED: &'static str = "GOAL_CLOSED";
    pub const GOAL_ACHIEVED: &'static str = "GOAL_ACHIEVED";
    pub const GOAL_DATE_NOT_VALID: &'static str = "GOAL_DATE_NOT_VALID";
    pub const GOAL_LIMIT_REACHED: &'static str = "GOAL_LIMIT_REACHED";
    pub const CONTRIBUTION_NOT_FOUND: &'static str = "CONTRIBUTION_NOT_FOUND";
    pub const CONTRIBUTION_DATE_NOT_VALID: &'static str = "CONTRIBUTION_DATE_NOT_VALID";
    pub const CONTRIBUTION_LIMIT_REACHED: &'static str = "CONTRIBUTION_LIMIT_REACHED";
    pub const PLACE_NOT_FOUND: &'static str = "GOAL_PLACE_NOT_FOUND";
    pub const PLACE_NOT_ALLOWED: &'static str = "GOAL_PLACE_NOT_ALLOWED";
    pub const MONEY_NOT_THERE: &'static str = "GOAL_MONEY_NOT_THERE";
    pub const MONEY_OUT_OF_RANGE: &'static str = "GOAL_MONEY_OUT_OF_RANGE";
    pub const PLACE_LIMIT_REACHED: &'static str = "GOAL_PLACE_LIMIT_REACHED";
    /// Capital's, as are the three of an id, so that the app reads one code for one rule.
    pub const CONVERTED_AMOUNT_NOT_VALID: &'static str = "CONVERTED_AMOUNT_NOT_VALID";
    pub const RECORD_ID_NOT_VALID: &'static str = "VALIDATION_FAILED";
    pub const RECORD_ID_TAKEN: &'static str = "RECORD_ID_TAKEN";
    pub const RECORD_DELETED: &'static str = "RECORD_DELETED";
    pub const UNAVAILABLE: &'static str = "GOALS_UNAVAILABLE";
}

impl AppError for GoalsError {
    fn code(&self) -> &'static str {
        match self {
            Self::GoalNotFound => Self::GOAL_NOT_FOUND,
            Self::GoalClosed => Self::GOAL_CLOSED,
            Self::GoalAchieved => Self::GOAL_ACHIEVED,
            Self::GoalDateNotValid => Self::GOAL_DATE_NOT_VALID,
            Self::GoalLimitReached => Self::GOAL_LIMIT_REACHED,
            Self::ContributionNotFound => Self::CONTRIBUTION_NOT_FOUND,
            Self::ContributionDateNotValid => Self::CONTRIBUTION_DATE_NOT_VALID,
            Self::ContributionLimitReached => Self::CONTRIBUTION_LIMIT_REACHED,
            Self::PlaceNotFound => Self::PLACE_NOT_FOUND,
            Self::PlaceNotAllowed => Self::PLACE_NOT_ALLOWED,
            Self::MoneyNotThere => Self::MONEY_NOT_THERE,
            Self::MoneyOutOfRange => Self::MONEY_OUT_OF_RANGE,
            Self::PlaceLimitReached => Self::PLACE_LIMIT_REACHED,
            Self::ConvertedAmountNotValid => Self::CONVERTED_AMOUNT_NOT_VALID,
            Self::RecordIdNotValid | Self::MoveIdNotValid(_) => Self::RECORD_ID_NOT_VALID,
            Self::RecordIdTaken => Self::RECORD_ID_TAKEN,
            Self::RecordDeleted => Self::RECORD_DELETED,
            Self::Unavailable(_) => Self::UNAVAILABLE,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::GoalNotFound | Self::ContributionNotFound | Self::PlaceNotFound => {
                ErrorKind::NotFound
            }
            Self::GoalDateNotValid
            | Self::ContributionDateNotValid
            | Self::ConvertedAmountNotValid
            | Self::PlaceNotAllowed
            | Self::RecordIdNotValid
            | Self::MoveIdNotValid(_) => ErrorKind::Validation,
            Self::GoalClosed
            | Self::GoalAchieved
            | Self::GoalLimitReached
            | Self::ContributionLimitReached
            | Self::MoneyNotThere
            | Self::MoneyOutOfRange
            | Self::PlaceLimitReached
            | Self::RecordIdTaken
            | Self::RecordDeleted => ErrorKind::Conflict,
            Self::Unavailable(_) => ErrorKind::Unavailable,
        }
    }
}

impl From<ClaimError> for GoalsError {
    fn from(error: ClaimError) -> Self {
        match error {
            ClaimError::IdNotValid => Self::RecordIdNotValid,
            ClaimError::Taken => Self::RecordIdTaken,
            ClaimError::Deleted => Self::RecordDeleted,
        }
    }
}

/// No sum of what a person may keep passes a figure, so one that does comes from what a port
/// answered.
impl From<FigureTooLarge> for GoalsError {
    fn from(error: FigureTooLarge) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

/// A page whose cursor cannot be written.
impl From<KernelError> for GoalsError {
    fn from(error: KernelError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_has_its_code_its_kind_and_a_message() {
        use ErrorKind::{Conflict, NotFound, Unavailable, Validation};
        for (error, code, kind) in [
            (GoalsError::GoalNotFound, "GOAL_NOT_FOUND", NotFound),
            (GoalsError::GoalClosed, "GOAL_CLOSED", Conflict),
            (GoalsError::GoalAchieved, "GOAL_ACHIEVED", Conflict),
            (
                GoalsError::GoalDateNotValid,
                "GOAL_DATE_NOT_VALID",
                Validation,
            ),
            (GoalsError::GoalLimitReached, "GOAL_LIMIT_REACHED", Conflict),
            (
                GoalsError::ContributionNotFound,
                "CONTRIBUTION_NOT_FOUND",
                NotFound,
            ),
            (
                GoalsError::ContributionDateNotValid,
                "CONTRIBUTION_DATE_NOT_VALID",
                Validation,
            ),
            (
                GoalsError::ContributionLimitReached,
                "CONTRIBUTION_LIMIT_REACHED",
                Conflict,
            ),
            (GoalsError::PlaceNotFound, "GOAL_PLACE_NOT_FOUND", NotFound),
            (
                GoalsError::PlaceNotAllowed,
                "GOAL_PLACE_NOT_ALLOWED",
                Validation,
            ),
            (GoalsError::MoneyNotThere, "GOAL_MONEY_NOT_THERE", Conflict),
            (
                GoalsError::MoneyOutOfRange,
                "GOAL_MONEY_OUT_OF_RANGE",
                Conflict,
            ),
            (
                GoalsError::PlaceLimitReached,
                "GOAL_PLACE_LIMIT_REACHED",
                Conflict,
            ),
            (
                GoalsError::ConvertedAmountNotValid,
                "CONVERTED_AMOUNT_NOT_VALID",
                Validation,
            ),
            (
                GoalsError::from(ClaimError::IdNotValid),
                "VALIDATION_FAILED",
                Validation,
            ),
            (
                GoalsError::MoveIdNotValid(RefusedIds::Both),
                "VALIDATION_FAILED",
                Validation,
            ),
            (
                GoalsError::from(ClaimError::Taken),
                "RECORD_ID_TAKEN",
                Conflict,
            ),
            (
                GoalsError::from(ClaimError::Deleted),
                "RECORD_DELETED",
                Conflict,
            ),
            (
                GoalsError::Unavailable("the cause".into()),
                "GOALS_UNAVAILABLE",
                Unavailable,
            ),
            (
                GoalsError::from(FigureTooLarge),
                "GOALS_UNAVAILABLE",
                Unavailable,
            ),
            (
                GoalsError::from(KernelError::InvalidCursor),
                "GOALS_UNAVAILABLE",
                Unavailable,
            ),
        ] {
            assert_eq!((error.code(), error.kind()), (code, kind));
            let message = error.to_string();
            assert!(!message.is_empty() && !message.contains("the cause"));
        }
    }
}
