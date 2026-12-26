//! The claim of an id, the kernel's, with goals' error: how a goal, a contribution or a move is made
//! once under the ids the app gives it (BAR-50 spec §3.7; ADR-0056, ADR-0058).

use barras_kernel::claim::{self, ClaimId};
use time::OffsetDateTime;

use crate::domain::contribution::{ContributionId, MoveIds};
use crate::domain::errors::{GoalsError, RefusedIds};
use crate::domain::goal::GoalId;

pub use barras_kernel::claim::{Content, Made, RecordKind};

/// One try at making a record of goals' under the id, or the ids, the app gave it.
pub type Attempt<I, T> = claim::Attempt<I, T, GoalsError>;

/// The id of a record as its claim holds it, whatever its kind.
pub trait Claimable: Copy {
    fn claim(self) -> ClaimId;
}

impl Claimable for GoalId {
    fn claim(self) -> ClaimId {
        ClaimId::from_uuid(self.as_uuid())
    }
}

impl Claimable for ContributionId {
    fn claim(self) -> ClaimId {
        ClaimId::from_uuid(self.as_uuid())
    }
}

/// Whether a first try at `now` may take the id.
pub fn may_be_new(id: impl Claimable, now: OffsetDateTime) -> Result<(), GoalsError> {
    Ok(id.claim().may_be_new(now)?)
}

/// Whether a first try at a move may take both its ids, and which it may not.
pub fn move_may_be_new(ids: MoveIds, now: OffsetDateTime) -> Result<(), GoalsError> {
    let refused = match (may_be_new(ids.from(), now), may_be_new(ids.to(), now)) {
        (Ok(()), Ok(())) => return Ok(()),
        (Err(_), Ok(())) => RefusedIds::From,
        (Ok(()), Err(_)) => RefusedIds::To,
        (Err(_), Err(_)) => RefusedIds::Both,
    };
    Err(GoalsError::MoveIdNotValid(refused))
}

#[cfg(test)]
mod tests {
    use barras_kernel::uuid_at;
    use time::Duration;
    use time::macros::datetime;

    use super::*;

    #[test]
    fn a_move_needs_both_its_ids_to_be_new() {
        let now = datetime!(2026-12-25 12:00 UTC);
        let id = |at| ContributionId::from_uuid(uuid_at(at));
        let old = || id(now - Duration::days(91));
        let new = id(now);
        assert!(move_may_be_new(MoveIds::new(new, id(now)).unwrap(), now).is_ok());
        for (from, to, refused) in [
            (old(), new, RefusedIds::From),
            (new, old(), RefusedIds::To),
            (old(), old(), RefusedIds::Both),
        ] {
            let error = move_may_be_new(MoveIds::new(from, to).unwrap(), now).unwrap_err();
            assert!(matches!(error, GoalsError::MoveIdNotValid(ids) if ids == refused));
        }
    }
}
