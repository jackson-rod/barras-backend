//! `SettingsError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;

use barras_kernel::{AppError, ErrorKind};
use thiserror::Error;

/// What lay behind a failure of a store or of another module, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the settings module. Its `Display` is the message for developers, which the
/// client receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes
/// what the caller sent, nor the cause of a failure.
#[derive(Debug, Error)]
pub enum SettingsError {
    /// A step after the first, or the completion, before the person has saved their name.
    #[error("the name must be saved before this step")]
    NameRequired,
    /// A time zone whose name Postgres does not hold.
    #[error("the time zone does not exist")]
    TimeZoneUnknown,
    /// Postgres did not answer, or the identity use case behind the name was unavailable.
    #[error("the settings store is unavailable")]
    Unavailable(#[source] Cause),
    /// The push service could not be reached, or refused the request whole. No route answers
    /// it; the command `notify` prints it.
    #[error("the push service is unavailable")]
    PushUnavailable(#[source] Cause),
    /// The push service refused our credentials, and so the request whole: it surely took nothing. No
    /// route answers it either.
    #[error("the push service refused the credentials")]
    PushRefused(#[source] Cause),
}

// The codes as constants too, for the routes that list them.
impl SettingsError {
    pub const NAME_REQUIRED: &'static str = "ONBOARDING_NAME_REQUIRED";
    pub const TIME_ZONE_UNKNOWN: &'static str = "TIME_ZONE_UNKNOWN";
    pub const UNAVAILABLE: &'static str = "SETTINGS_UNAVAILABLE";
    pub const PUSH_UNAVAILABLE: &'static str = "PUSH_UNAVAILABLE";
    pub const PUSH_REFUSED: &'static str = "PUSH_REFUSED";
}

impl AppError for SettingsError {
    fn code(&self) -> &'static str {
        match self {
            Self::NameRequired => Self::NAME_REQUIRED,
            Self::TimeZoneUnknown => Self::TIME_ZONE_UNKNOWN,
            Self::Unavailable(_) => Self::UNAVAILABLE,
            Self::PushUnavailable(_) => Self::PUSH_UNAVAILABLE,
            Self::PushRefused(_) => Self::PUSH_REFUSED,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::NameRequired => ErrorKind::Conflict,
            Self::TimeZoneUnknown => ErrorKind::Validation,
            Self::Unavailable(_) | Self::PushUnavailable(_) | Self::PushRefused(_) => {
                ErrorKind::Unavailable
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_error() -> [(SettingsError, &'static str, ErrorKind); 5] {
        [
            (
                SettingsError::NameRequired,
                "ONBOARDING_NAME_REQUIRED",
                ErrorKind::Conflict,
            ),
            (
                SettingsError::TimeZoneUnknown,
                "TIME_ZONE_UNKNOWN",
                ErrorKind::Validation,
            ),
            (
                SettingsError::Unavailable("postgres did not answer".into()),
                "SETTINGS_UNAVAILABLE",
                ErrorKind::Unavailable,
            ),
            (
                SettingsError::PushUnavailable("the push service did not answer".into()),
                "PUSH_UNAVAILABLE",
                ErrorKind::Unavailable,
            ),
            (
                SettingsError::PushRefused("the access token did not answer".into()),
                "PUSH_REFUSED",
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
            SettingsError::Unavailable("postgres did not answer".into()),
            SettingsError::PushUnavailable("the push service did not answer".into()),
            SettingsError::PushRefused("the access token did not answer".into()),
        ] {
            assert!(!error.to_string().contains("did not answer"), "{error}");
            let source = error.source().map(ToString::to_string);
            assert!(
                source.is_some_and(|text| text.ends_with("did not answer")),
                "{error}"
            );
        }
    }
}
