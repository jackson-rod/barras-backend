//! The answer of capital's routes that make a thing once however many times it is sent: a record,
//! under the id the app gives it (ADR-0056), or the draft of a receipt, by its text.

use barras_capital::domain::claim::Made;
use barras_capital::domain::errors::CapitalError;

use crate::envelope::ApiResult;
use crate::made;

pub(super) fn answer<T, D: From<T>>(
    made: Result<Made<T>, CapitalError>,
    message: &'static str,
) -> ApiResult<D> {
    made::answer(made, message, |error| match error {
        CapitalError::RecordIdNotValid => &["id"],
        _ => &[],
    })
}
