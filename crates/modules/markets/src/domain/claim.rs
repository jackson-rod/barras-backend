//! The claim of an id, the kernel's, with markets' error: how a list or a price alert is made once
//! under the id the app gives it (ADR-0056; BAR-57 plan R5).

use barras_kernel::claim::{self, ClaimId};
use time::OffsetDateTime;

use super::errors::MarketsError;

pub use barras_kernel::claim::{Content, Made, RecordKind};

/// One try at making a record of markets' under the id the app gave it.
pub type Attempt<I, T> = claim::Attempt<I, T, MarketsError>;

/// Whether a first try at `now` may take the id.
pub fn may_be_new(id: impl Into<ClaimId>, now: OffsetDateTime) -> Result<(), MarketsError> {
    Ok(id.into().may_be_new(now)?)
}

#[cfg(test)]
mod tests {
    use barras_kernel::uuid_at;
    use time::Duration;
    use time::macros::datetime;

    use super::*;

    #[test]
    fn an_id_too_old_to_be_new_is_not_valid() {
        let now = datetime!(2027-01-01 12:00 UTC);
        let id = |age| ClaimId::from_uuid(uuid_at(now - age));
        assert!(may_be_new(id(Duration::days(90)), now).is_ok());
        let refused = may_be_new(id(Duration::days(91)), now);
        assert!(matches!(refused, Err(MarketsError::RecordIdNotValid)));
    }
}
