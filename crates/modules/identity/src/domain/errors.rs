//! `IdentityError`: one variant per failure case of the module, each with a stable code.

use barras_kernel::{AppError, ErrorKind};
use thiserror::Error;

/// A failure of the identity module. Its `Display` is the message for developers, which the
/// client receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes
/// what the caller sent.
#[derive(Debug, Error)]
pub enum IdentityError {
    /// A system the module needs did not answer: the example's one failure.
    #[error("a system the identity module needs did not answer")]
    Unavailable,
}

impl AppError for IdentityError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "IDENTITY_UNAVAILABLE",
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::Unavailable => ErrorKind::Unavailable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_has_its_code_its_kind_and_a_message() {
        let error = IdentityError::Unavailable;
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        assert_eq!(error.kind(), ErrorKind::Unavailable);
        assert!(!error.to_string().is_empty());
    }
}
