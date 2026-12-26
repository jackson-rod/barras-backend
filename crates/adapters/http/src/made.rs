//! The answer of the routes that make a thing once however many times it is sent, whichever module
//! they are of (ADR-0056).

use barras_kernel::AppError;
use barras_kernel::claim::Made;

use crate::envelope::{ApiResult, ApiSuccess};
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// 201 for the try that made the record, 200 for a repeat, which answers the record as it is now.
/// `refused_ids` gives the fields that hold the ids the module refuses for their age, judged past the
/// body, by the clock and only of an id nothing has claimed; none for any other error. Each is a field
/// that breaks its rule like any other, so the answer names it.
pub(crate) fn answer<T, D: From<T>, E: AppError>(
    made: Result<Made<T>, E>,
    message: &'static str,
    refused_ids: fn(&E) -> &'static [&'static str],
) -> ApiResult<D> {
    match made {
        Ok(Made::First(record)) => Ok(ApiSuccess::created(message, record.into())),
        Ok(Made::Repeat(record)) => Ok(ApiSuccess::ok(message, record.into())),
        Err(error) => Err(match refused_ids(&error) {
            [] => error.into(),
            fields => ids_not_valid(fields),
        }),
    }
}

fn ids_not_valid(fields: &[&str]) -> ApiError {
    let mut refusals = Refusals::default();
    for field in fields {
        refusals.refuse(*field, IS_NOT_VALID);
    }
    refusals.into_error()
}
