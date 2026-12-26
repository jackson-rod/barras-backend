//! A row of `barras.goals` and the goal it holds.

use barras_goals::domain::amount::Amount;
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::goal::{Achievement, Goal, GoalId};
use barras_goals::domain::name::GoalName;
use barras_kernel::Currency;
use rust_decimal::Decimal;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{GOALS, unreadable};

/// A row of `barras.goals`, without its person, whom every statement names.
pub(super) struct GoalRow {
    pub(super) id: Uuid,
    pub(super) name: String,
    pub(super) target: Decimal,
    pub(super) currency: String,
    pub(super) due_on: Option<Date>,
    pub(super) achieved_at: Option<OffsetDateTime>,
    pub(super) achieved_by_hand: bool,
    pub(super) closed_at: Option<OffsetDateTime>,
    pub(super) created_at: OffsetDateTime,
    pub(super) updated_at: OffsetDateTime,
}

impl From<Goal> for GoalRow {
    fn from(goal: Goal) -> Self {
        Self {
            id: goal.id.as_uuid(),
            name: goal.name.as_str().to_owned(),
            target: goal.target.amount(),
            currency: goal.currency.as_str().to_owned(),
            due_on: goal.due_on,
            achieved_at: goal.achieved.map(|achieved| achieved.at),
            achieved_by_hand: goal.achieved.is_some_and(|achieved| achieved.by_hand),
            closed_at: goal.closed_at,
            created_at: goal.created_at,
            updated_at: goal.updated_at,
        }
    }
}

impl TryFrom<GoalRow> for Goal {
    type Error = GoalsError;

    fn try_from(row: GoalRow) -> Result<Self, GoalsError> {
        Ok(Self {
            id: GoalId::from_uuid(row.id),
            name: GoalName::parse(&row.name).map_err(|_| unreadable(GOALS))?,
            target: Amount::new(row.target).map_err(|_| unreadable(GOALS))?,
            // By its shape alone, so that one the list no longer offers still reads.
            currency: Currency::new(&row.currency).map_err(|_| unreadable(GOALS))?,
            due_on: row.due_on,
            achieved: row.achieved_at.map(|at| Achievement {
                at,
                by_hand: row.achieved_by_hand,
            }),
            closed_at: row.closed_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError as _;
    use time::macros::{date, datetime};

    use super::*;

    const AT: OffsetDateTime = datetime!(2026-12-25 12:00 UTC);

    fn goal(achieved: Option<Achievement>) -> Goal {
        Goal {
            id: GoalId::generate(),
            name: GoalName::parse("Viaje").unwrap(),
            target: Amount::new(Decimal::new(12_345, 2)).unwrap(),
            currency: Currency::USD,
            due_on: Some(date!(2027 - 06 - 30)),
            achieved,
            closed_at: achieved.map(|_| AT + time::Duration::days(3)),
            created_at: AT,
            updated_at: AT + time::Duration::days(1),
        }
    }

    #[test]
    fn a_goal_reads_back_as_it_was_written() {
        let achieved = |by_hand| Some(Achievement { at: AT, by_hand });
        for achieved in [None, achieved(false), achieved(true)] {
            let goal = goal(achieved);
            let read = Goal::try_from(GoalRow::from(goal.clone()));
            assert_eq!(read.unwrap(), goal);
        }
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut GoalRow); 3] = [
            |row| row.name = " ".to_owned(),
            |row| row.target = Decimal::ZERO,
            |row| row.currency = "pesos".to_owned(),
        ];
        for breaks in broken {
            let mut row = GoalRow::from(goal(None));
            breaks(&mut row);
            let error = Goal::try_from(row).unwrap_err();
            assert_eq!(error.code(), GoalsError::UNAVAILABLE);
        }
    }
}
