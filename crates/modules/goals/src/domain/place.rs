//! `Place`: an account or an investment of the person's, as goals reads it through its port (BAR-50
//! spec §3.3, §3.8). Capital keeps them.

use barras_kernel::{Currency, Figure, define_id};

use crate::domain::errors::GoalsError;

define_id!(
    /// Identifies an account: capital's id, as a type of goals' own.
    AccountId
);

define_id!(
    /// Identifies an investment: capital's id, as a type of goals' own.
    InvestmentId
);

/// Where money set aside is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlaceId {
    Account(AccountId),
    Investment(InvestmentId),
}

/// What a place is now. Its id says whether it is an account or an investment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub id: PlaceId,
    pub currency: Currency,
    /// Whether it may hold the money of a goal: a credit card may not, since what it holds is a debt.
    pub takes_goals: bool,
    /// What it holds, in its currency: an account's balance, which may be below 0, or an
    /// investment's value as Home gives it.
    pub holds: Figure,
    pub is_archived: bool,
}

/// What the person's active and achieved goals have in a place, all together, in its currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetAside {
    pub place: PlaceId,
    pub amount: Figure,
}

/// What says whether each of some places covers what is set aside there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Coverage {
    pub places: Vec<Place>,
    /// A place with nothing set aside may be left out.
    pub set_aside: Vec<SetAside>,
}

/// The place `id` of those the person has; one that is missing is another person's, or none.
pub fn among(places: &[Place], id: PlaceId) -> Result<&Place, GoalsError> {
    let mut places = places.iter();
    places
        .find(|place| place.id == id)
        .ok_or(GoalsError::PlaceNotFound)
}

impl Place {
    /// Whether money may be taken from it: an archived one gives back what a goal has there.
    pub fn may_give(&self) -> Result<(), GoalsError> {
        if self.takes_goals {
            Ok(())
        } else {
            Err(GoalsError::PlaceNotAllowed)
        }
    }

    /// Whether it may receive money for a goal.
    pub fn may_receive(&self) -> Result<(), GoalsError> {
        if self.is_archived {
            return Err(GoalsError::PlaceNotFound);
        }
        self.may_give()
    }
}

impl Coverage {
    /// Whether `place` holds at least what is set aside there. An archived one holds nothing.
    pub fn covers(&self, place: &Place) -> bool {
        let mut set_aside = self.set_aside.iter();
        let set_aside = set_aside.find(|set_aside| set_aside.place == place.id);
        let needed = set_aside.map_or(Figure::ZERO, |set_aside| set_aside.amount);
        !place.is_archived && place.holds >= needed
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::domain::amount::tests::figure;

    /// An active account that holds `holds`.
    pub(crate) fn place(currency: Currency, holds: &str) -> Place {
        Place {
            id: PlaceId::Account(AccountId::generate()),
            currency,
            takes_goals: true,
            holds: figure(holds),
            is_archived: false,
        }
    }

    fn code(answer: Result<(), GoalsError>) -> Option<&'static str> {
        answer.err().map(|error| error.code())
    }

    #[test]
    fn an_archived_place_gives_and_does_not_receive_and_a_card_does_neither() {
        let active = place(Currency::COP, "1");
        let archived = Place {
            is_archived: true,
            ..active.clone()
        };
        let card = Place {
            takes_goals: false,
            ..active.clone()
        };
        let not_allowed = Some("GOAL_PLACE_NOT_ALLOWED");
        for (place, gives, receives) in [
            (active, None, None),
            (archived, None, Some("GOAL_PLACE_NOT_FOUND")),
            (card, not_allowed, not_allowed),
        ] {
            assert_eq!(code(place.may_give()), gives);
            assert_eq!(code(place.may_receive()), receives);
        }
    }

    #[test]
    fn a_place_that_is_not_the_person_s_is_not_found() {
        let [one, other] = [(); 2].map(|()| place(Currency::COP, "1"));
        let places = [one.clone()];
        assert_eq!(among(&places, one.id).unwrap(), &one);
        assert_eq!(
            among(&places, other.id).unwrap_err().code(),
            "GOAL_PLACE_NOT_FOUND"
        );
    }

    #[test]
    fn a_place_covers_what_it_holds_to_the_cent_unless_it_is_archived() {
        let place = place(Currency::COP, "100.00");
        let covers = |set_aside: Option<&str>, place: &Place| {
            let set_aside = set_aside.map(|amount| SetAside {
                place: place.id,
                amount: figure(amount),
            });
            let coverage = Coverage {
                places: vec![],
                set_aside: set_aside.into_iter().collect(),
            };
            coverage.covers(place)
        };
        assert!(covers(Some("100.00"), &place));
        assert!(!covers(Some("100.01"), &place));
        assert!(covers(None, &place));
        let owes = Place {
            holds: figure("-0.01"),
            ..place.clone()
        };
        assert!(!covers(None, &owes));
        let archived = Place {
            is_archived: true,
            ..place
        };
        assert!(!covers(Some("1.00"), &archived));
    }
}
