//! `Movement`: a dated event of one investment (BAR-22 spec §3.7).

use barras_kernel::define_id;
use thiserror::Error;
use time::OffsetDateTime;

use crate::domain::amount::Amount;
use crate::domain::movement_kind::{MovementKind, MovementShape};
use crate::domain::quantity::{Quantity, UnitPrice};

define_id!(
    /// Identifies a movement.
    MovementId
);

/// What a movement carries, by the shape of its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovementFigures {
    Trade {
        quantity: Quantity,
        unit_price: UnitPrice,
    },
    Price {
        unit_price: UnitPrice,
    },
    Cash {
        amount: Amount,
    },
}

impl MovementFigures {
    pub fn shape(self) -> MovementShape {
        match self {
            Self::Trade { .. } => MovementShape::Trade,
            Self::Price { .. } => MovementShape::Price,
            Self::Cash { .. } => MovementShape::Cash,
        }
    }
}

/// The figures are not those the kind carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the figures are not those the movement's kind carries")]
pub struct MovementError;

/// A movement to record, as the person sends it. Its figures fit its kind: the constructor holds
/// it. Whether the investment's class takes the kind is judged later, against the stored class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewMovement {
    kind: MovementKind,
    occurred_at: OffsetDateTime,
    figures: MovementFigures,
}

impl NewMovement {
    pub fn new(
        kind: MovementKind,
        occurred_at: OffsetDateTime,
        figures: MovementFigures,
    ) -> Result<Self, MovementError> {
        if figures.shape() != kind.shape() {
            return Err(MovementError);
        }
        Ok(Self {
            kind,
            occurred_at,
            figures,
        })
    }

    /// When the person says it happened.
    pub fn occurred_at(&self) -> OffsetDateTime {
        self.occurred_at
    }

    /// The movement as it is kept: under `id`, at the instant its date is recorded as.
    pub fn record(self, id: MovementId, occurred_at: OffsetDateTime) -> Movement {
        Movement {
            id,
            kind: self.kind,
            occurred_at,
            figures: self.figures,
        }
    }
}

/// A movement of an investment, as recorded: it never changes. Its fields are private, so that
/// none is built whose figures do not fit its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Movement {
    id: MovementId,
    kind: MovementKind,
    occurred_at: OffsetDateTime,
    figures: MovementFigures,
}

impl Movement {
    /// A movement read back from where it is kept.
    pub fn new(
        id: MovementId,
        kind: MovementKind,
        occurred_at: OffsetDateTime,
        figures: MovementFigures,
    ) -> Result<Self, MovementError> {
        Ok(NewMovement::new(kind, occurred_at, figures)?.record(id, occurred_at))
    }

    pub fn id(&self) -> MovementId {
        self.id
    }

    pub fn kind(&self) -> MovementKind {
        self.kind
    }

    pub fn occurred_at(&self) -> OffsetDateTime {
        self.occurred_at
    }

    pub fn figures(&self) -> MovementFigures {
        self.figures
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::FixedCode;
    use rust_decimal::Decimal;
    use time::Duration;

    use super::*;

    const SENT: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn every_shape_of_figures() -> [MovementFigures; 3] {
        let quantity = Quantity::new(Decimal::TWO).unwrap();
        let unit_price = UnitPrice::new(Decimal::TEN).unwrap();
        let amount = Amount::new(Decimal::TEN).unwrap();
        [
            MovementFigures::Trade {
                quantity,
                unit_price,
            },
            MovementFigures::Price { unit_price },
            MovementFigures::Cash { amount },
        ]
    }

    #[test]
    fn figures_have_the_shape_of_their_variant() {
        assert_eq!(
            every_shape_of_figures().map(MovementFigures::shape),
            [
                MovementShape::Trade,
                MovementShape::Price,
                MovementShape::Cash
            ]
        );
    }

    #[test]
    fn a_kind_takes_the_figures_of_its_shape_and_refuses_any_other() {
        assert_eq!(MovementKind::ALL.len(), 7);
        for &kind in MovementKind::ALL {
            for figures in every_shape_of_figures() {
                let fits = figures.shape() == kind.shape();
                let new = NewMovement::new(kind, SENT, figures);
                assert_eq!(new.is_ok(), fits, "{kind:?} with {figures:?}");
                let stored = Movement::new(MovementId::generate(), kind, SENT, figures);
                assert_eq!(stored.is_ok(), fits, "{kind:?} with {figures:?}");
            }
        }
    }

    #[test]
    fn a_movement_is_recorded_under_its_id_at_the_instant_given_to_it() {
        let [figures, ..] = every_shape_of_figures();
        let new = NewMovement::new(MovementKind::Buy, SENT, figures).unwrap();
        assert_eq!(new.occurred_at(), SENT);

        let (id, recorded_at) = (MovementId::generate(), SENT - Duration::minutes(1));
        let movement = new.record(id, recorded_at);
        assert_eq!(movement.id(), id);
        assert_eq!(movement.kind(), MovementKind::Buy);
        assert_eq!(movement.occurred_at(), recorded_at);
        assert_eq!(movement.figures(), figures);
        let read_back = Movement::new(id, MovementKind::Buy, recorded_at, figures);
        assert_eq!(read_back, Ok(movement));
    }

    #[test]
    fn debug_hides_what_a_movement_carries() {
        for figures in every_shape_of_figures() {
            let shown = format!("{figures:?}");
            assert!(shown.contains("(******)"), "{shown}");
            assert!(
                !shown.contains(|character: char| character.is_ascii_digit()),
                "{shown}"
            );
        }
    }
}
