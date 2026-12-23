//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod count_tagged_headlines;
mod list_headlines;
mod record_headlines;

pub use count_tagged_headlines::CountTaggedHeadlines;
pub use list_headlines::{ListHeadlines, ListHeadlinesInput, ListHeadlinesOutput};
pub use record_headlines::{RecordHeadlines, RecordHeadlinesOutput, Refusals};

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Debug;

    use barras_kernel::AppError;

    use crate::domain::errors::NewsError;

    /// Asserts that a use case failed with the error of `code`.
    pub(crate) fn assert_code<T: Debug>(result: Result<T, NewsError>, code: &str) {
        assert_eq!(result.unwrap_err().code(), code);
    }
}
