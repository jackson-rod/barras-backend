//! `Held`: what a goal has in a place, and `SavedGoal`, a goal with all it has (BAR-50 spec §3.3,
//! §3.4; BAR-51 plan R3).

use barras_kernel::Figure;
use barras_kernel::record_key::{Keyed, RecordKey};
use rust_decimal::Decimal;

use crate::domain::amount::Amount;
use crate::domain::errors::GoalsError;
use crate::domain::goal::{Goal, GoalId, GoalKey};
use crate::domain::place::PlaceId;

/// What a goal has in one place, over 0 in both currencies: a place with nothing has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    pub place: PlaceId,
    /// In the goal's currency.
    pub amount: Amount,
    /// In the place's currency: `amount` again when it is the goal's.
    pub in_place: Amount,
}

impl Held {
    /// What a goal has in `place` once its contributions there add up to `amount` in its currency and
    /// to `in_place` in the place's, `None` when nothing is left. It is over 0 in both or 0 in both,
    /// or the money was not there; and under 10^18 in both. The store reads its sums with it too.
    pub fn of(
        place: PlaceId,
        amount: Decimal,
        in_place: Decimal,
    ) -> Result<Option<Self>, GoalsError> {
        if amount.is_zero() && in_place.is_zero() {
            return Ok(None);
        }
        if amount <= Decimal::ZERO || in_place <= Decimal::ZERO {
            return Err(GoalsError::MoneyNotThere);
        }
        let kept = |sum| Amount::new(sum).map_err(|_| GoalsError::MoneyOutOfRange);
        Ok(Some(Self {
            place,
            amount: kept(amount)?,
            in_place: kept(in_place)?,
        }))
    }
}

/// A goal and what it has in each place, in no order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedGoal {
    pub goal: Goal,
    pub held: Vec<Held>,
}

impl SavedGoal {
    /// What was added less what was taken back, in the goal's currency.
    pub fn saved(&self) -> Figure {
        // At most 10,000 places under 10^18 each, which a `Decimal` adds exactly.
        Figure::of_amount(self.held.iter().map(|held| held.amount.amount()).sum())
    }
}

impl Keyed<GoalId> for SavedGoal {
    fn key(&self) -> GoalKey {
        RecordKey::of(&self.goal)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::domain::amount::tests::{amount, figure};
    use crate::domain::goal::tests::goal;
    use crate::domain::place::AccountId;

    #[test]
    fn a_place_has_money_in_both_currencies_or_in_neither_under_10_to_the_18() {
        let place = PlaceId::Account(AccountId::generate());
        let answer = |in_goal: &str, in_place: &str| {
            let [in_goal, in_place] =
                [in_goal, in_place].map(|text| Decimal::from_str_exact(text).unwrap());
            Held::of(place, in_goal, in_place).map_err(|error| error.code())
        };
        let largest = "999999999999999999.99";
        let held = Held {
            place,
            amount: amount(largest),
            in_place: amount("0.01"),
        };
        assert_eq!(answer(largest, "0.01"), Ok(Some(held)));
        assert_eq!(answer("0.00", "0.00"), Ok(None));
        for (in_goal, in_place) in [
            ("0", "1"),
            ("1", "0"),
            ("-1", "1"),
            ("1", "-1"),
            ("-1", "-1"),
        ] {
            assert_eq!(answer(in_goal, in_place), Err("GOAL_MONEY_NOT_THERE"));
        }
        for (in_goal, in_place) in [("1000000000000000000", "1"), ("1", "1000000000000000000")] {
            assert_eq!(answer(in_goal, in_place), Err("GOAL_MONEY_OUT_OF_RANGE"));
        }
    }

    #[test]
    fn what_is_saved_is_the_sum_of_what_each_place_holds_in_the_goal_s_currency() {
        let held = |in_goal, in_place| Held {
            place: PlaceId::Account(AccountId::generate()),
            amount: amount(in_goal),
            in_place: amount(in_place),
        };
        let mut goal = SavedGoal {
            goal: goal("100"),
            held: vec![],
        };
        assert_eq!(goal.saved(), Figure::ZERO);
        goal.held = vec![held("10.50", "1"), held("4.25", "4.25")];
        assert_eq!(goal.saved(), figure("14.75"));
        assert!(!format!("{goal:?}").contains("10.50"));
    }
}
