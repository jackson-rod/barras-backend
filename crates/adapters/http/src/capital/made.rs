//! The answer of the routes that make a thing once however many times it is sent: a record, under the id the
//! app gives it (ADR-0056), or the draft of a receipt, by its text.

use barras_capital::domain::claim::Made;
use barras_capital::domain::errors::CapitalError;

use crate::envelope::{ApiResult, ApiSuccess};
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// 201 for the try that made the record, 200 for a repeat, which answers the record as it is now.
pub(super) fn answer<T, D: From<T>>(
    made: Result<Made<T>, CapitalError>,
    message: &'static str,
) -> ApiResult<D> {
    match made {
        Ok(Made::First(record)) => Ok(ApiSuccess::created(message, record.into())),
        Ok(Made::Repeat(record)) => Ok(ApiSuccess::ok(message, record.into())),
        Err(error) => Err(refused(error)),
    }
}

/// The age of an id is judged past the body, by the clock and only of an id nothing has claimed,
/// but it is a field that breaks its rule like any other: the answer names it.
fn refused(error: CapitalError) -> ApiError {
    if matches!(error, CapitalError::RecordIdNotValid) {
        let mut refusals = Refusals::default();
        refusals.refuse("id", IS_NOT_VALID);
        return refusals.into_error();
    }
    error.into()
}
