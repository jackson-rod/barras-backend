//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod get_instrument;
mod list_instruments;

pub use get_instrument::GetInstrument;
pub use list_instruments::{ListInstruments, ListInstrumentsInput};

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Debug;

    use barras_kernel::AppError;

    use crate::domain::errors::MarketsError;

    /// Asserts that a use case failed with the error of `code`.
    pub(crate) fn assert_code<T: Debug>(result: Result<T, MarketsError>, code: &str) {
        assert_eq!(result.unwrap_err().code(), code);
    }
}
