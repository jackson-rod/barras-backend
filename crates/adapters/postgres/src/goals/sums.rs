//! What the contributions add up to, on every read, each by one grouped statement (BAR-51 plan R3).

use std::collections::HashMap;

use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::goal::{Goal, GoalId};
use barras_goals::domain::held::{Held, SavedGoal};
use barras_goals::domain::place::{PlaceId, SetAside};
use barras_goals::domain::summary::ActiveGoals;
use barras_kernel::{Currency, Figure, UserId};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::contribution_row::place_of;
use super::{CONTRIBUTIONS, GOALS, database, unreadable};

/// Each of the person's `goals` with what it has in each place, in the order given.
pub(super) async fn with_held(
    connection: &mut PgConnection,
    user: UserId,
    goals: Vec<Goal>,
) -> Result<Vec<SavedGoal>, GoalsError> {
    let ids: Vec<Uuid> = goals.iter().map(|goal| goal.id.as_uuid()).collect();
    let rows = sqlx::query_as!(
        HeldRow,
        r#"SELECT goal_id, account_id, investment_id,
                  sum(CASE kind WHEN 'add' THEN amount ELSE -amount END) AS "amount!",
                  sum(CASE kind WHEN 'add' THEN 1 ELSE -1 END * COALESCE(place_amount, amount))
                      AS "in_place!"
           FROM barras.goal_contributions
           WHERE goal_id = ANY($1) AND user_id = $2
           GROUP BY goal_id, account_id, investment_id"#,
        &ids,
        user.as_uuid(),
    )
    .fetch_all(connection)
    .await
    .map_err(database)?;
    let mut held: HashMap<GoalId, Vec<Held>> = HashMap::new();
    for row in rows {
        let goal = GoalId::from_uuid(row.goal_id);
        held.entry(goal).or_default().extend(row.held()?);
    }
    let goals = goals.into_iter().map(|goal| SavedGoal {
        held: held.remove(&goal.id).unwrap_or_default(),
        goal,
    });
    Ok(goals.collect())
}

/// What a goal has in one place.
struct HeldRow {
    goal_id: Uuid,
    account_id: Option<Uuid>,
    investment_id: Option<Uuid>,
    amount: Decimal,
    in_place: Decimal,
}

impl HeldRow {
    /// None when the goal took back all it had there. No write leaves a sum `Held` refuses, so one is
    /// a row that cannot be read, never the refusal of a write.
    fn held(self) -> Result<Option<Held>, GoalsError> {
        let place = place_of(self.account_id, self.investment_id)?;
        Held::of(place, self.amount, self.in_place).map_err(|_| unreadable(CONTRIBUTIONS))
    }
}

/// `GoalStore::active`.
pub(super) async fn active(pool: &PgPool, user: UserId) -> Result<Vec<ActiveGoals>, GoalsError> {
    // Each goal's contributions are added up first: a plain join would count its target once for each
    // of them.
    let rows = sqlx::query!(
        r#"SELECT g.currency, count(*) AS "count!", sum(g.target) AS "targets!",
                  COALESCE(sum(c.saved), 0) AS "saved!"
           FROM barras.goals g
           CROSS JOIN LATERAL (
               SELECT sum(CASE kind WHEN 'add' THEN amount ELSE -amount END) AS saved
               FROM barras.goal_contributions
               WHERE goal_id = g.id
           ) c
           WHERE g.user_id = $1 AND g.achieved_at IS NULL AND g.closed_at IS NULL
           GROUP BY g.currency
           ORDER BY g.currency COLLATE "C""#,
        user.as_uuid(),
    )
    .fetch_all(pool)
    .await
    .map_err(database)?;
    let goals = rows.into_iter().map(|row| {
        Ok(ActiveGoals {
            currency: Currency::new(&row.currency).map_err(|_| unreadable(GOALS))?,
            count: usize::try_from(row.count).map_err(|_| unreadable(GOALS))?,
            saved: Figure::of_sum(row.saved)?,
            targets: Figure::of_sum(row.targets)?,
        })
    });
    goals.collect()
}

/// `GoalStore::set_aside`.
pub(super) async fn set_aside(
    pool: &PgPool,
    user: UserId,
    places: &[PlaceId],
) -> Result<Vec<SetAside>, GoalsError> {
    let (mut accounts, mut investments) = (vec![], vec![]);
    for place in places {
        match place {
            PlaceId::Account(id) => accounts.push(id.as_uuid()),
            PlaceId::Investment(id) => investments.push(id.as_uuid()),
        }
    }
    let rows = sqlx::query!(
        r#"SELECT c.account_id, c.investment_id,
                  sum(CASE c.kind WHEN 'add' THEN 1 ELSE -1 END
                      * COALESCE(c.place_amount, c.amount)) AS "amount!"
           FROM barras.goal_contributions c
           JOIN barras.goals g ON g.id = c.goal_id
           WHERE g.user_id = $1 AND g.closed_at IS NULL
             AND (c.account_id = ANY($2) OR c.investment_id = ANY($3))
           GROUP BY c.account_id, c.investment_id
           HAVING sum(CASE c.kind WHEN 'add' THEN 1 ELSE -1 END
                      * COALESCE(c.place_amount, c.amount)) <> 0"#,
        user.as_uuid(),
        &accounts,
        &investments,
    )
    .fetch_all(pool)
    .await
    .map_err(database)?;
    let set_aside = rows.into_iter().map(|row| {
        Ok(SetAside {
            place: place_of(row.account_id, row.investment_id)?,
            amount: Figure::of_sum(row.amount)?,
        })
    });
    set_aside.collect()
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError as _;

    use super::*;

    #[test]
    fn a_sum_no_write_leaves_is_a_row_that_cannot_be_read() {
        let row = |amount: i64, in_place: i64| HeldRow {
            goal_id: Uuid::now_v7(),
            account_id: Some(Uuid::now_v7()),
            investment_id: None,
            amount: amount.into(),
            in_place: in_place.into(),
        };
        assert_eq!(row(0, 0).held().unwrap(), None);
        assert!(row(2, 1).held().unwrap().is_some());
        for (amount, in_place) in [(-1, -1), (1, 0)] {
            let error = row(amount, in_place).held().unwrap_err();
            assert_eq!(error.code(), GoalsError::UNAVAILABLE);
        }
    }
}
