//! `MeasuredGoal`: a goal as every answer shows it, with its progress and where its money is (BAR-50
//! spec §3.4).

use std::cmp::Reverse;

use barras_kernel::Currency;
use thiserror::Error;
use time::Date;

use crate::domain::errors::GoalsError;
use crate::domain::goal::Goal;
use crate::domain::held::{Held, SavedGoal};
use crate::domain::place::{Coverage, Place, PlaceId, among};
use crate::domain::progress::Progress;

/// What a goal has in a place, as an answer shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldIn {
    pub held: Held,
    /// The place's, which is that of `held.in_place`.
    pub currency: Currency,
    /// Whether the place holds at least what all the person's active and achieved goals set aside
    /// there.
    pub is_covered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredGoal {
    pub goal: Goal,
    pub progress: Progress,
    /// The largest first, in the goal's currency.
    pub held_in: Vec<HeldIn>,
}

/// A contribution's place is not among those of its person: none is ever deleted, so the port did not
/// answer whole.
#[derive(Debug, Error)]
#[error("a place that holds a goal's money was not answered")]
pub struct PlaceMissing;

/// The place `id`, which holds or held money of a goal.
pub fn place_of(places: &[Place], id: PlaceId) -> Result<&Place, GoalsError> {
    among(places, id).map_err(|_| GoalsError::Unavailable(Box::new(PlaceMissing)))
}

impl MeasuredGoal {
    /// On `today`, the person's current day, with every place of `saved` in `coverage`.
    pub fn of(saved: SavedGoal, coverage: &Coverage, today: Date) -> Result<Self, GoalsError> {
        let progress = Progress::of(&saved.goal, saved.saved(), today)?;
        let mut held = saved.held;
        held.sort_by_key(|held| (Reverse(held.amount), held.place));
        let held_in = held.into_iter().map(|held| {
            let place = place_of(&coverage.places, held.place)?;
            Ok(HeldIn {
                held,
                currency: place.currency,
                is_covered: coverage.covers(place),
            })
        });
        Ok(Self {
            goal: saved.goal,
            progress,
            held_in: held_in.collect::<Result<_, GoalsError>>()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::macros::date;

    use super::*;
    use crate::domain::amount::tests::{amount, figure};
    use crate::domain::goal::tests::goal;
    use crate::domain::place::SetAside;
    use crate::domain::place::tests::place;

    const TODAY: Date = date!(2026 - 12 - 25);

    #[test]
    fn the_places_come_the_largest_first_each_with_its_currency_and_whether_it_covers() {
        let small = place(Currency::USD, "10");
        let large = place(Currency::COP, "50");
        let held = |place: &Place, in_goal, in_place| Held {
            place: place.id,
            amount: amount(in_goal),
            in_place: amount(in_place),
        };
        let saved = SavedGoal {
            goal: goal("100"),
            held: vec![held(&small, "20", "5"), held(&large, "30", "30")],
        };
        let mut coverage = Coverage {
            places: vec![small.clone(), large.clone()],
            set_aside: vec![
                SetAside {
                    place: small.id,
                    amount: figure("5"),
                },
                // Another goal has money there too.
                SetAside {
                    place: large.id,
                    amount: figure("50.01"),
                },
            ],
        };

        let measured = MeasuredGoal::of(saved.clone(), &coverage, TODAY).unwrap();

        let shown = measured.held_in.iter();
        let shown: Vec<_> = shown
            .map(|shown| (shown.held.place, shown.currency, shown.is_covered))
            .collect();
        assert_eq!(
            shown,
            [
                (large.id, Currency::COP, false),
                (small.id, Currency::USD, true)
            ]
        );
        assert_eq!(measured.progress.saved, figure("50"));

        coverage.places.pop();
        let missing = MeasuredGoal::of(saved, &coverage, TODAY).unwrap_err();
        assert_eq!(missing.code(), "GOALS_UNAVAILABLE");
    }
}
