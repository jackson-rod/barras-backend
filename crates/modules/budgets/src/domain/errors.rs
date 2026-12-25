//! `BudgetsError`: one variant per failure case of the module, each with a stable code.

use std::error::Error as StdError;

use barras_kernel::{AppError, ErrorKind};
use thiserror::Error;

/// What lay behind a failure of a port, for the logs alone.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// A failure of the budgets module. Its `Display` is the message for developers, which the
/// client receives verbatim for every kind but `Internal` and `Unavailable`: it never quotes
/// what the caller sent, nor the cause of a failure.
#[derive(Debug, Error)]
pub enum BudgetsError {
    /// The person has no budget with that id. Another person's answers the same.
    #[error("the budget does not exist")]
    BudgetNotFound,
    /// The category is not one of the person's own, or is archived, or is of income.
    #[error("the category does not exist")]
    CategoryNotFound,
    /// The person has a budget on that category and period already.
    #[error("there is a budget on that category and period already")]
    BudgetExists,
    /// The store did not answer, or what the budgets are measured against did not.
    #[error("the budgets are unavailable")]
    Unavailable(#[source] Cause),
}

// The codes as constants too, for the routes that list them.
impl BudgetsError {
    pub const BUDGET_NOT_FOUND: &'static str = "BUDGET_NOT_FOUND";
    /// Capital's, so that the app reads one code wherever it names a category.
    pub const CATEGORY_NOT_FOUND: &'static str = "CATEGORY_NOT_FOUND";
    pub const BUDGET_EXISTS: &'static str = "BUDGET_EXISTS";
    pub const UNAVAILABLE: &'static str = "BUDGETS_UNAVAILABLE";
}

impl AppError for BudgetsError {
    fn code(&self) -> &'static str {
        match self {
            Self::BudgetNotFound => Self::BUDGET_NOT_FOUND,
            Self::CategoryNotFound => Self::CATEGORY_NOT_FOUND,
            Self::BudgetExists => Self::BUDGET_EXISTS,
            Self::Unavailable(_) => Self::UNAVAILABLE,
        }
    }

    fn kind(&self) -> ErrorKind {
        match self {
            Self::BudgetNotFound | Self::CategoryNotFound => ErrorKind::NotFound,
            Self::BudgetExists => ErrorKind::Conflict,
            Self::Unavailable(_) => ErrorKind::Unavailable,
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
                BudgetsError::BudgetNotFound,
                "BUDGET_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                BudgetsError::CategoryNotFound,
                "CATEGORY_NOT_FOUND",
                ErrorKind::NotFound,
            ),
            (
                BudgetsError::BudgetExists,
                "BUDGET_EXISTS",
                ErrorKind::Conflict,
            ),
            (
                BudgetsError::Unavailable("the cause".into()),
                "BUDGETS_UNAVAILABLE",
                ErrorKind::Unavailable,
            ),
        ] {
            assert_eq!((error.code(), error.kind()), (code, kind));
            let message = error.to_string();
            assert!(!message.is_empty() && !message.contains("the cause"));
        }
    }
}
