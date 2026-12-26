//! `Contribution`: money a person sets aside for a goal, or takes back from it (BAR-50 spec §3.3).
//! It moves no money: it says that part of what a place holds is for the goal (ADR-0058).

use barras_kernel::fixed_code::FixedCode;
use barras_kernel::record_key::{Keyed, RecordId, RecordKey};
use barras_kernel::{Currency, define_id};
use thiserror::Error;
use time::OffsetDateTime;

use crate::domain::amount::Amount;
use crate::domain::goal::GoalId;
use crate::domain::place::PlaceId;

define_id!(
    /// Identifies a contribution.
    ContributionId
);

define_id!(
    /// Identifies a move, which its two contributions share: the id of the one that takes the money
    /// back.
    MoveId
);

impl RecordId for ContributionId {
    fn read(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

/// Which way a contribution goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContributionKind {
    Add,
    TakeBack,
}

impl FixedCode for ContributionKind {
    const ALL: &'static [Self] = &[Self::Add, Self::TakeBack];

    fn code(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::TakeBack => "take_back",
        }
    }
}

/// A contribution as recorded: it is never edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contribution {
    pub id: ContributionId,
    pub goal: GoalId,
    pub kind: ContributionKind,
    /// In the goal's currency.
    pub amount: Amount,
    pub place: PlaceId,
    /// What it is in the place's currency, when that is not the goal's.
    pub place_amount: Option<Amount>,
    /// The move it is half of.
    pub move_id: Option<MoveId>,
    pub occurred_at: OffsetDateTime,
    pub created_at: OffsetDateTime,
}

/// A contribution as the person says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContributionDetails {
    pub kind: ContributionKind,
    pub amount: Amount,
    pub place: PlaceId,
    pub place_amount: Option<Amount>,
    pub occurred_at: OffsetDateTime,
}

/// A contribution to record: its place is the person's and may take it, and its date is judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewContribution {
    pub details: ContributionDetails,
    pub place_currency: Currency,
}

/// A move names one place or one id twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a move goes from one place to another, under two ids")]
pub struct SameTwiceError;

/// The place a move takes the money from and the one it takes it to, never the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MovePlaces {
    from: PlaceId,
    to: PlaceId,
}

/// The ids of the two contributions a move makes, never the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveIds {
    from: ContributionId,
    to: ContributionId,
}

impl MovePlaces {
    pub fn new(from: PlaceId, to: PlaceId) -> Result<Self, SameTwiceError> {
        if from == to {
            return Err(SameTwiceError);
        }
        Ok(Self { from, to })
    }

    pub fn from(self) -> PlaceId {
        self.from
    }

    pub fn to(self) -> PlaceId {
        self.to
    }
}

impl MoveIds {
    pub fn new(from: ContributionId, to: ContributionId) -> Result<Self, SameTwiceError> {
        if from == to {
            return Err(SameTwiceError);
        }
        Ok(Self { from, to })
    }

    /// The id of the `take_back`.
    pub fn from(self) -> ContributionId {
        self.from
    }

    /// The id of the `add`.
    pub fn to(self) -> ContributionId {
        self.to
    }

    /// What the two contributions share.
    pub fn move_id(self) -> MoveId {
        MoveId::from_uuid(self.from.as_uuid())
    }
}

/// A move of a goal's money from one place to another, as the person says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveDetails {
    pub places: MovePlaces,
    /// In the goal's currency.
    pub amount: Amount,
    /// What it is in the currency of the place it leaves, when that is not the goal's.
    pub from_amount: Option<Amount>,
    /// What it is in the currency of the place it reaches, when that is not the goal's.
    pub to_amount: Option<Amount>,
    pub occurred_at: OffsetDateTime,
}

/// A move to record: its places are the person's and may take it, and its date is judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMove {
    pub details: MoveDetails,
    pub from_currency: Currency,
    pub to_currency: Currency,
}

/// Where a contribution stands among those of its goal.
pub type ContributionKey = RecordKey<ContributionId>;

impl Keyed<ContributionId> for Contribution {
    fn key(&self) -> ContributionKey {
        RecordKey::new(self.occurred_at, self.id)
    }
}

impl Contribution {
    /// The money in the place's currency.
    pub fn in_place(&self) -> Amount {
        self.place_amount.unwrap_or(self.amount)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;
    use crate::domain::place::AccountId;

    #[test]
    fn the_codes_of_the_kinds_are_these() {
        assert_catalog::<ContributionKind>(&["add", "take_back"], "move");
    }

    #[test]
    fn a_move_has_two_places_and_two_ids() {
        let place = || PlaceId::Account(AccountId::generate());
        let (from, to) = (place(), place());
        let places = MovePlaces::new(from, to).unwrap();
        assert_eq!((places.from(), places.to()), (from, to));
        assert_eq!(MovePlaces::new(from, from), Err(SameTwiceError));

        let (from, to) = (ContributionId::generate(), ContributionId::generate());
        let ids = MoveIds::new(from, to).unwrap();
        assert_eq!((ids.from(), ids.to()), (from, to));
        assert_eq!(ids.move_id().as_uuid(), from.as_uuid());
        let refused = MoveIds::new(to, to).unwrap_err();
        assert!(!refused.to_string().is_empty());
    }
}
