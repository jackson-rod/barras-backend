//! `CapitalError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;
use std::time::Duration;

use barras_kernel::{AppError, ErrorKind};
use thiserror::Error;

use super::figure::FigureTooLarge;

/// What lay behind a failure of a store, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the capital module. Its `Display` is the message for developers, which the
/// client receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes
/// what the caller sent, nor the cause of a failure.
#[derive(Debug, Error)]
pub enum CapitalError {
    /// No active account of the person has that id: none, another person's or an archived one.
    #[error("the account was not found")]
    AccountNotFound,
    /// The person holds `ACCOUNT_LIMIT` active accounts already, or `ACCOUNT_TOTAL_LIMIT` with the
    /// archived ones.
    #[error("the person holds the most accounts allowed")]
    AccountLimitReached,
    /// An archive of an account whose balance is not 0.
    #[error("an account is archived only with a balance of 0")]
    AccountNotEmpty,
    /// A correction of a balance by hand, or a transaction, would take the account's balance or its
    /// opening balance past what is stored exactly.
    #[error("the account's balance would be out of range")]
    BalanceOutOfRange,
    /// A balance below 0 written by hand in an account that is no credit card.
    #[error("the balance does not fit the account's kind")]
    BalanceNotAllowed,
    /// An institution given to a cash account, or none to an account of another kind.
    #[error("the institution does not fit the account's kind")]
    InstitutionNotAllowed,
    /// No active investment of the person has that id: none, another person's or an archived one.
    #[error("the investment was not found")]
    InvestmentNotFound,
    /// A link to an instrument the catalog does not list, of another class or currency than the
    /// investment's, or of a bank product, which follows no instrument.
    #[error("the investment cannot be linked to that instrument")]
    InstrumentNotLinkable,
    /// The person holds `INVESTMENT_LIMIT` active investments already, or `INVESTMENT_TOTAL_LIMIT`
    /// with the archived ones.
    #[error("the person holds the most investments allowed")]
    InvestmentLimitReached,
    /// An archive of an investment whose quantity is not 0.
    #[error("an investment is archived only with a quantity of 0")]
    InvestmentNotEmpty,
    /// The investment has no movement with that id.
    #[error("the movement was not found")]
    MovementNotFound,
    /// The investment has `MOVEMENT_LIMIT` movements already, or the person has deleted
    /// `DELETED_LIMIT` records.
    #[error(
        "the investment has the most movements it may have, or the person deleted the most records"
    )]
    MovementLimitReached,
    /// A kind of movement the investment's class does not take.
    #[error("the investment's class does not take that kind of movement")]
    MovementKindNotAllowed,
    /// A date after the server's clock, past what is forgiven, or before 1900.
    #[error("a movement's date is neither in the future nor before 1900")]
    MovementDateNotValid,
    /// At some date, the investment would have given away more than it held.
    #[error("the investment would hold less than 0 at some date")]
    HoldingWouldBeNegative,
    /// A figure of the investment would pass what is stored exactly.
    #[error("the movement would take the investment's figures out of range")]
    HoldingOutOfRange,
    /// No active category of the person's own has that id: none, another person's or an archived
    /// one.
    #[error("the category was not found")]
    CategoryNotFound,
    /// The person holds `CATEGORY_LIMIT` active categories of their own already, or
    /// `CATEGORY_TOTAL_LIMIT` with the archived ones.
    #[error("the person holds the most categories allowed")]
    CategoryLimitReached,
    /// Another active category of the person's, of the same kind, has that name, in any case.
    #[error("the person has an active category of that kind and name")]
    CategoryNameTaken,
    /// The person has no transaction with that id.
    #[error("the transaction was not found")]
    TransactionNotFound,
    /// The person keeps `TRANSACTION_LIMIT` transactions already, or has deleted `DELETED_LIMIT`
    /// records.
    #[error("the person keeps the most transactions allowed, or deleted the most records")]
    TransactionLimitReached,
    /// A date after the server's clock, past what is forgiven, or before 1900.
    #[error("a transaction's date is neither in the future nor before 1900")]
    TransactionDateNotValid,
    /// The person has no repetition with that id.
    #[error("the repetition was not found")]
    RepetitionNotFound,
    /// The person has `REPETITION_LIMIT` repetitions already.
    #[error("the person has the most repetitions allowed")]
    RepetitionLimitReached,
    /// The person has no transfer with that id.
    #[error("the transfer was not found")]
    TransferNotFound,
    /// The person keeps `TRANSFER_LIMIT` transfers already, or has deleted `DELETED_LIMIT` records.
    #[error("the person keeps the most transfers allowed, or deleted the most records")]
    TransferLimitReached,
    /// Money that moves between two currencies came without the amount in the second, or money that
    /// moves within one came with it.
    #[error("the amount in the other currency goes with two currencies alone")]
    ConvertedAmountNotValid,
    /// The person has no open draft with that id: none, another person's or a closed one.
    #[error("the draft was not found")]
    DraftNotFound,
    /// The person has `DRAFT_LIMIT` drafts to confirm already, or `DRAFT_TOTAL_LIMIT` with the closed
    /// ones.
    #[error("the person has the most drafts allowed")]
    DraftLimitReached,
    /// The source was read before, and the transaction made from it is still there.
    #[error("the receipt was recorded already")]
    ReceiptAlreadyRecorded,
    /// The person had read as many receipts as they may in an hour, until `retry_after` has passed.
    #[error("too many receipts read")]
    RateLimited { retry_after: Duration },
    /// The id a record was sent with holds other content of the person's, or is another person's:
    /// one answer for both, which never tells whose it is.
    #[error("the id is of another record")]
    RecordIdTaken,
    /// The person deleted the record that was made under that id.
    #[error("the record of that id was deleted")]
    RecordDeleted,
    /// The id a record was sent with is no UUID version 7, or was made too long ago or too far
    /// ahead to be a new one. The HTTP adapter names the field.
    #[error("a new record's id is a UUID version 7 of the last 90 days")]
    RecordIdNotValid,
    /// The person's plan does not include the month asked for.
    #[error("the user's plan does not include this month")]
    PlanRequired,
    /// Postgres did not answer, or Valkey, which counts the readings.
    #[error("capital is unavailable")]
    Unavailable(#[source] Cause),
}

// The codes as constants too, for the routes that list them.
impl CapitalError {
    pub const ACCOUNT_NOT_FOUND: &'static str = "ACCOUNT_NOT_FOUND";
    pub const ACCOUNT_LIMIT_REACHED: &'static str = "ACCOUNT_LIMIT_REACHED";
    pub const ACCOUNT_NOT_EMPTY: &'static str = "ACCOUNT_NOT_EMPTY";
    pub const BALANCE_OUT_OF_RANGE: &'static str = "BALANCE_OUT_OF_RANGE";
    pub const BALANCE_NOT_ALLOWED: &'static str = "BALANCE_NOT_ALLOWED";
    pub const INSTITUTION_NOT_ALLOWED: &'static str = "INSTITUTION_NOT_ALLOWED";
    pub const INVESTMENT_NOT_FOUND: &'static str = "INVESTMENT_NOT_FOUND";
    pub const INSTRUMENT_NOT_LINKABLE: &'static str = "INSTRUMENT_NOT_LINKABLE";
    pub const INVESTMENT_LIMIT_REACHED: &'static str = "INVESTMENT_LIMIT_REACHED";
    pub const INVESTMENT_NOT_EMPTY: &'static str = "INVESTMENT_NOT_EMPTY";
    pub const MOVEMENT_NOT_FOUND: &'static str = "MOVEMENT_NOT_FOUND";
    pub const MOVEMENT_LIMIT_REACHED: &'static str = "MOVEMENT_LIMIT_REACHED";
    pub const MOVEMENT_KIND_NOT_ALLOWED: &'static str = "MOVEMENT_KIND_NOT_ALLOWED";
    pub const MOVEMENT_DATE_NOT_VALID: &'static str = "MOVEMENT_DATE_NOT_VALID";
    pub const HOLDING_WOULD_BE_NEGATIVE: &'static str = "HOLDING_WOULD_BE_NEGATIVE";
    pub const HOLDING_OUT_OF_RANGE: &'static str = "HOLDING_OUT_OF_RANGE";
    pub const CATEGORY_NOT_FOUND: &'static str = "CATEGORY_NOT_FOUND";
    pub const CATEGORY_LIMIT_REACHED: &'static str = "CATEGORY_LIMIT_REACHED";
    pub const CATEGORY_NAME_TAKEN: &'static str = "CATEGORY_NAME_TAKEN";
    pub const TRANSACTION_NOT_FOUND: &'static str = "TRANSACTION_NOT_FOUND";
    pub const TRANSACTION_LIMIT_REACHED: &'static str = "TRANSACTION_LIMIT_REACHED";
    pub const REPETITION_NOT_FOUND: &'static str = "REPETITION_NOT_FOUND";
    pub const REPETITION_LIMIT_REACHED: &'static str = "REPETITION_LIMIT_REACHED";
    pub const TRANSFER_NOT_FOUND: &'static str = "TRANSFER_NOT_FOUND";
    pub const TRANSFER_LIMIT_REACHED: &'static str = "TRANSFER_LIMIT_REACHED";
    pub const CONVERTED_AMOUNT_NOT_VALID: &'static str = "CONVERTED_AMOUNT_NOT_VALID";
    pub const TRANSACTION_DATE_NOT_VALID: &'static str = "TRANSACTION_DATE_NOT_VALID";
    pub const DRAFT_NOT_FOUND: &'static str = "DRAFT_NOT_FOUND";
    pub const DRAFT_LIMIT_REACHED: &'static str = "DRAFT_LIMIT_REACHED";
    pub const RECEIPT_ALREADY_RECORDED: &'static str = "RECEIPT_ALREADY_RECORDED";
    pub const RATE_LIMITED: &'static str = "RATE_LIMITED";
    pub const RECORD_ID_TAKEN: &'static str = "RECORD_ID_TAKEN";
    pub const RECORD_DELETED: &'static str = "RECORD_DELETED";
    /// The code of any field that breaks its rule, since the id is one (ADR-0056).
    pub const RECORD_ID_NOT_VALID: &'static str = "VALIDATION_FAILED";
    pub const PLAN_REQUIRED: &'static str = "PLAN_REQUIRED";
    pub const UNAVAILABLE: &'static str = "CAPITAL_UNAVAILABLE";
}

impl CapitalError {
    /// Money past what the figures hold, which no person's reaches: the person's input is not to
    /// blame, so it is an outage and its cause goes to the log (BAR-26 plan R1).
    pub(crate) fn too_large(error: FigureTooLarge) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

impl AppError for CapitalError {
    fn code(&self) -> &'static str {
        match self {
            Self::AccountNotFound => Self::ACCOUNT_NOT_FOUND,
            Self::AccountLimitReached => Self::ACCOUNT_LIMIT_REACHED,
            Self::AccountNotEmpty => Self::ACCOUNT_NOT_EMPTY,
            Self::BalanceOutOfRange => Self::BALANCE_OUT_OF_RANGE,
            Self::BalanceNotAllowed => Self::BALANCE_NOT_ALLOWED,
            Self::InstitutionNotAllowed => Self::INSTITUTION_NOT_ALLOWED,
            Self::InvestmentNotFound => Self::INVESTMENT_NOT_FOUND,
            Self::InstrumentNotLinkable => Self::INSTRUMENT_NOT_LINKABLE,
            Self::InvestmentLimitReached => Self::INVESTMENT_LIMIT_REACHED,
            Self::InvestmentNotEmpty => Self::INVESTMENT_NOT_EMPTY,
            Self::MovementNotFound => Self::MOVEMENT_NOT_FOUND,
            Self::MovementLimitReached => Self::MOVEMENT_LIMIT_REACHED,
            Self::MovementKindNotAllowed => Self::MOVEMENT_KIND_NOT_ALLOWED,
            Self::MovementDateNotValid => Self::MOVEMENT_DATE_NOT_VALID,
            Self::HoldingWouldBeNegative => Self::HOLDING_WOULD_BE_NEGATIVE,
            Self::HoldingOutOfRange => Self::HOLDING_OUT_OF_RANGE,
            Self::CategoryNotFound => Self::CATEGORY_NOT_FOUND,
            Self::CategoryLimitReached => Self::CATEGORY_LIMIT_REACHED,
            Self::CategoryNameTaken => Self::CATEGORY_NAME_TAKEN,
            Self::TransactionNotFound => Self::TRANSACTION_NOT_FOUND,
            Self::TransactionLimitReached => Self::TRANSACTION_LIMIT_REACHED,
            Self::TransactionDateNotValid => Self::TRANSACTION_DATE_NOT_VALID,
            Self::RepetitionNotFound => Self::REPETITION_NOT_FOUND,
            Self::RepetitionLimitReached => Self::REPETITION_LIMIT_REACHED,
            Self::TransferNotFound => Self::TRANSFER_NOT_FOUND,
            Self::TransferLimitReached => Self::TRANSFER_LIMIT_REACHED,
            Self::ConvertedAmountNotValid => Self::CONVERTED_AMOUNT_NOT_VALID,
            Self::DraftNotFound => Self::DRAFT_NOT_FOUND,
            Self::DraftLimitReached => Self::DRAFT_LIMIT_REACHED,
            Self::ReceiptAlreadyRecorded => Self::RECEIPT_ALREADY_RECORDED,
            Self::RateLimited { .. } => Self::RATE_LIMITED,
            Self::RecordIdTaken => Self::RECORD_ID_TAKEN,
            Self::RecordDeleted => Self::RECORD_DELETED,
            Self::RecordIdNotValid => Self::RECORD_ID_NOT_VALID,
            Self::PlanRequired => Self::PLAN_REQUIRED,
            Self::Unavailable(_) => Self::UNAVAILABLE,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::AccountNotFound
            | Self::InvestmentNotFound
            | Self::MovementNotFound
            | Self::CategoryNotFound
            | Self::TransactionNotFound
            | Self::RepetitionNotFound
            | Self::TransferNotFound
            | Self::DraftNotFound => ErrorKind::NotFound,
            Self::AccountLimitReached
            | Self::DraftLimitReached
            | Self::ReceiptAlreadyRecorded
            | Self::AccountNotEmpty
            | Self::BalanceOutOfRange
            | Self::InvestmentLimitReached
            | Self::InvestmentNotEmpty
            | Self::MovementLimitReached
            | Self::HoldingWouldBeNegative
            | Self::HoldingOutOfRange
            | Self::CategoryLimitReached
            | Self::CategoryNameTaken
            | Self::TransactionLimitReached
            | Self::RepetitionLimitReached
            | Self::TransferLimitReached
            | Self::RecordIdTaken
            | Self::RecordDeleted => ErrorKind::Conflict,
            Self::BalanceNotAllowed
            | Self::InstitutionNotAllowed
            | Self::InstrumentNotLinkable
            | Self::MovementKindNotAllowed
            | Self::MovementDateNotValid
            | Self::TransactionDateNotValid
            | Self::ConvertedAmountNotValid
            | Self::RecordIdNotValid => ErrorKind::Validation,
            Self::PlanRequired => ErrorKind::Forbidden,
            Self::RateLimited { .. } => ErrorKind::RateLimited,
            Self::Unavailable(_) => ErrorKind::Unavailable,
        }
    }

    fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after } => Some(*retry_after),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_error() -> [(CapitalError, &'static str, ErrorKind); 36] {
        [
            (
                CapitalError::RecordIdTaken,
                "RECORD_ID_TAKEN",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::RecordDeleted,
                "RECORD_DELETED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::RecordIdNotValid,
                "VALIDATION_FAILED",
                ErrorKind::Validation,
            ),
            (
                CapitalError::PlanRequired,
                "PLAN_REQUIRED",
                ErrorKind::Forbidden,
            ),
            (
                CapitalError::TransactionLimitReached,
                "TRANSACTION_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::AccountNotFound,
                "ACCOUNT_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                CapitalError::AccountLimitReached,
                "ACCOUNT_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::AccountNotEmpty,
                "ACCOUNT_NOT_EMPTY",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::BalanceOutOfRange,
                "BALANCE_OUT_OF_RANGE",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::BalanceNotAllowed,
                "BALANCE_NOT_ALLOWED",
                ErrorKind::Validation,
            ),
            (
                CapitalError::InstitutionNotAllowed,
                "INSTITUTION_NOT_ALLOWED",
                ErrorKind::Validation,
            ),
            (
                CapitalError::InvestmentNotFound,
                "INVESTMENT_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                CapitalError::InstrumentNotLinkable,
                "INSTRUMENT_NOT_LINKABLE",
                ErrorKind::Validation,
            ),
            (
                CapitalError::InvestmentLimitReached,
                "INVESTMENT_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::InvestmentNotEmpty,
                "INVESTMENT_NOT_EMPTY",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::MovementNotFound,
                "MOVEMENT_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                CapitalError::MovementLimitReached,
                "MOVEMENT_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::MovementKindNotAllowed,
                "MOVEMENT_KIND_NOT_ALLOWED",
                ErrorKind::Validation,
            ),
            (
                CapitalError::MovementDateNotValid,
                "MOVEMENT_DATE_NOT_VALID",
                ErrorKind::Validation,
            ),
            (
                CapitalError::HoldingWouldBeNegative,
                "HOLDING_WOULD_BE_NEGATIVE",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::HoldingOutOfRange,
                "HOLDING_OUT_OF_RANGE",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::CategoryNotFound,
                "CATEGORY_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                CapitalError::CategoryLimitReached,
                "CATEGORY_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::CategoryNameTaken,
                "CATEGORY_NAME_TAKEN",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::TransactionNotFound,
                "TRANSACTION_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                CapitalError::TransactionDateNotValid,
                "TRANSACTION_DATE_NOT_VALID",
                ErrorKind::Validation,
            ),
            (
                CapitalError::RepetitionNotFound,
                "REPETITION_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                CapitalError::RepetitionLimitReached,
                "REPETITION_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::TransferNotFound,
                "TRANSFER_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                CapitalError::TransferLimitReached,
                "TRANSFER_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::DraftNotFound,
                "DRAFT_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                CapitalError::DraftLimitReached,
                "DRAFT_LIMIT_REACHED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::ReceiptAlreadyRecorded,
                "RECEIPT_ALREADY_RECORDED",
                ErrorKind::Conflict,
            ),
            (
                CapitalError::RateLimited {
                    retry_after: Duration::from_secs(60),
                },
                "RATE_LIMITED",
                ErrorKind::RateLimited,
            ),
            (
                CapitalError::ConvertedAmountNotValid,
                "CONVERTED_AMOUNT_NOT_VALID",
                ErrorKind::Validation,
            ),
            (
                CapitalError::Unavailable("postgres did not answer".into()),
                "CAPITAL_UNAVAILABLE",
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
    fn a_limit_on_the_rate_alone_says_when_to_try_again() {
        let retry_after = Duration::from_secs(60);
        let limited = CapitalError::RateLimited { retry_after };
        assert_eq!(limited.retry_after(), Some(retry_after));
        assert_eq!(CapitalError::DraftLimitReached.retry_after(), None);
    }

    #[test]
    fn a_failure_keeps_its_cause_as_its_source_and_out_of_its_message() {
        let error = CapitalError::Unavailable("postgres did not answer".into());
        assert!(!error.to_string().contains("did not answer"));
        let source = error.source().map(ToString::to_string);
        assert!(source.is_some_and(|text| text.ends_with("did not answer")));
    }
}
