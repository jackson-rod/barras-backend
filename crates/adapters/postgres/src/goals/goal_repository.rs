//! `GoalStore` over `barras.goals` and `barras.goal_contributions` (BAR-50 spec §3.8, §3.10; BAR-51
//! plan R2 to R4, R8 to R11). Every statement names the person's id, so that no person reaches
//! another's.
//!
//! Each write is one step that takes its locks in the order of capital's: the person, the claims by
//! id (`claims`), the lock that orders the person's goals when the write may leave one more active,
//! the goal's row, then the places its contributions name, the investments by id and then the
//! accounts by id. `domain::ledger` decides, on what the step reads once it holds the goal, in
//! statements of their own: one that waited for a lock would read as of before its wait.

use async_trait::async_trait;
use barras_goals::domain::claim::{Attempt, Content, Made, RecordKind};
use barras_goals::domain::contribution::{
    Contribution, ContributionId, ContributionKey, MoveIds, NewContribution, NewMove,
};
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::goal::{Goal, GoalChange, GoalId, GoalKey, GoalState, NewGoal};
use barras_goals::domain::held::SavedGoal;
use barras_goals::domain::ledger::{self, Write};
use barras_goals::domain::limits::{ContributionCounts, GoalCounts};
use barras_goals::domain::place::{PlaceId, SetAside};
use barras_goals::domain::summary::ActiveGoals;
use barras_goals::ports::GoalStore;
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::record_key::page_of;
use barras_kernel::{Page, PageLimit, TimeZone, UserId};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool, Postgres};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::contribution_row::ContributionRow;
use super::goal_row::GoalRow;
use super::sums::{self, with_held};
use super::{CONTRIBUTIONS, GOALS, database, unreadable};
use crate::Pools;
use crate::claims::{Claimed, claiming, deleted, deleting};
use crate::person_lock::{Namespace, lock_person, step_holding};
use crate::pools::ONE_MOMENT;

/// A step that has begun, which writes nothing unless it is committed.
type Step = sqlx::Transaction<'static, Postgres>;

/// The person's goals and their contributions, on the primary pool.
#[derive(Debug, Clone)]
pub struct GoalRepository {
    pool: PgPool,
}

impl GoalRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }

    /// The step of a write that makes no record, which holds the person before anything else. Whom
    /// the purge took meanwhile has no goal it could find.
    async fn step(&self, user: UserId) -> Result<Step, GoalsError> {
        Ok(step_holding(&self.pool, user).await.map_err(database)?.0)
    }

    /// Records under `ids` what `write` says of the person's goal, once.
    async fn record<T: Send + Sync>(
        &self,
        user: UserId,
        goal: GoalId,
        ids: &[ContributionId],
        (sent, judged): (Content, Result<T, GoalsError>),
        at: OffsetDateTime,
        write: impl FnOnce(&T, ContributionCounts) -> Write<'_> + Send,
    ) -> Result<Made<SavedGoal>, GoalsError> {
        let tries: Vec<(Uuid, &Content)> = ids.iter().map(|id| (id.as_uuid(), &sent)).collect();
        let mut step = match claiming(&self.pool, user, &tries).await? {
            Claimed::First(step) => step,
            Claimed::Repeat(mut step) => {
                return locked_goal(&mut step, user, goal).await.map(Made::Repeat);
            }
        };
        let new = judged?;
        let before = locked_goal(&mut step, user, goal).await?;
        let counts = ContributionCounts {
            kept: kept(&mut step, user).await?,
            deleted: deleted(&mut step, user, at).await?,
        };
        let saved = store(step, user, before, write(&new, counts), at).await?;
        Ok(Made::First(saved))
    }

    /// The contribution `id` of the person's `goal`, with the other half when it is one of a move.
    async fn halves(
        &self,
        user: UserId,
        goal: GoalId,
        id: ContributionId,
    ) -> Result<Vec<Uuid>, GoalsError> {
        // The join is an outer one, so that no row means there is no such goal.
        let found = sqlx::query_scalar!(
            r#"SELECT c.id AS "id?"
               FROM barras.goals g
               LEFT JOIN barras.goal_contributions c
                   ON c.goal_id = g.id
                       AND (c.id = $3
                            OR c.move_id
                               = (SELECT move_id FROM barras.goal_contributions
                                  WHERE id = $3 AND user_id = $2))
               WHERE g.id = $1 AND g.user_id = $2"#,
            goal.as_uuid(),
            user.as_uuid(),
            id.as_uuid(),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        if found.is_empty() {
            return Err(GoalsError::GoalNotFound);
        }
        let ids: Vec<Uuid> = found.into_iter().flatten().collect();
        if ids.is_empty() {
            return Err(GoalsError::ContributionNotFound);
        }
        Ok(ids)
    }
}

#[async_trait]
impl GoalStore for GoalRepository {
    async fn day_in(&self, zone: &TimeZone, at: OffsetDateTime) -> Result<Date, GoalsError> {
        sqlx::query_scalar!(
            r#"SELECT ($1::timestamptz AT TIME ZONE $2::text)::date AS "day!""#,
            at,
            zone.as_str(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)
    }

    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<GoalId, NewGoal>,
        at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError> {
        let id = attempt.id;
        let mut step = match claiming(&self.pool, user, &[(id.as_uuid(), &attempt.sent)]).await? {
            Claimed::First(step) => step,
            Claimed::Repeat(mut step) => {
                return locked_goal(&mut step, user, id).await.map(Made::Repeat);
            }
        };
        let new = attempt.judged?;
        let counts = locked_counts(&mut step, user).await?;
        let goal = insert_goal(&mut step, user, ledger::open(id, new, counts, at)?).await?;
        step.commit().await.map_err(database)?;
        Ok(Made::First(SavedGoal { goal, held: vec![] }))
    }

    async fn find(&self, user: UserId, id: GoalId) -> Result<SavedGoal, GoalsError> {
        // One moment, so that a goal is never read beside contributions made since.
        let mut moment = self.pool.begin_with(ONE_MOMENT).await.map_err(database)?;
        let row = sqlx::query_as!(
            GoalRow,
            "SELECT id, name, target, currency, due_on, achieved_at, achieved_by_hand, closed_at, \
                    created_at, updated_at \
             FROM barras.goals \
             WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
        )
        .fetch_optional(&mut *moment)
        .await
        .map_err(database)?;
        let saved = saved(&mut moment, user, row).await?;
        moment.commit().await.map_err(database)?;
        Ok(saved)
    }

    async fn list(
        &self,
        user: UserId,
        state: GoalState,
        limit: PageLimit,
        after: Option<GoalKey>,
    ) -> Result<Page<SavedGoal>, GoalsError> {
        let mut moment = self.pool.begin_with(ONE_MOMENT).await.map_err(database)?;
        // The states are those of `Goal::state`. The first page starts at a key past every other,
        // which keeps the comparison in the index.
        let rows = sqlx::query_as!(
            GoalRow,
            "SELECT id, name, target, currency, due_on, achieved_at, achieved_by_hand, closed_at, \
                    created_at, updated_at \
             FROM barras.goals \
             WHERE user_id = $1 \
               AND CASE WHEN closed_at IS NOT NULL THEN 'closed' \
                        WHEN achieved_at IS NOT NULL THEN 'achieved' \
                        ELSE 'active' END = $2 \
               AND (created_at, id) \
                   < (COALESCE($3, 'infinity'::timestamptz), \
                      COALESCE($4, 'ffffffff-ffff-ffff-ffff-ffffffffffff'::uuid)) \
             ORDER BY created_at DESC, id DESC \
             LIMIT $5",
            user.as_uuid(),
            state.code(),
            after.map(GoalKey::occurred_at),
            after.map(|after| after.id().as_uuid()),
            i64::from(limit.get()) + 1,
        )
        .fetch_all(&mut *moment)
        .await
        .map_err(database)?;
        let goals = rows
            .into_iter()
            .map(Goal::try_from)
            .collect::<Result<_, _>>()?;
        let saved = with_held(&mut moment, user, goals).await?;
        moment.commit().await.map_err(database)?;
        Ok(page_of(saved, limit)?)
    }

    async fn active(&self, user: UserId) -> Result<Vec<ActiveGoals>, GoalsError> {
        sums::active(&self.pool, user).await
    }

    async fn set_aside(
        &self,
        user: UserId,
        places: &[PlaceId],
    ) -> Result<Vec<SetAside>, GoalsError> {
        sums::set_aside(&self.pool, user, places).await
    }

    async fn edit(
        &self,
        user: UserId,
        id: GoalId,
        change: GoalChange,
        today: Date,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        let mut step = self.step(user).await?;
        let counts = locked_counts(&mut step, user).await?;
        let before = locked_goal(&mut step, user, id).await?;
        let write = Write::Edit {
            change: &change,
            today,
            active_goals: counts.active,
        };
        store(step, user, before, write, at).await
    }

    async fn achieve(
        &self,
        user: UserId,
        id: GoalId,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        let mut step = self.step(user).await?;
        let before = locked_goal(&mut step, user, id).await?;
        store(step, user, before, Write::Achieve, at).await
    }

    async fn close(&self, user: UserId, id: GoalId, at: OffsetDateTime) -> Result<(), GoalsError> {
        let mut step = self.step(user).await?;
        let before = locked_goal(&mut step, user, id).await?;
        store(step, user, before, Write::Close, at).await.map(drop)
    }

    async fn contribute(
        &self,
        user: UserId,
        goal: GoalId,
        attempt: Attempt<ContributionId, NewContribution>,
        at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError> {
        let Attempt { id, sent, judged } = attempt;
        let tried = (sent, judged);
        self.record(user, goal, &[id], tried, at, |new, counts| {
            Write::Contribute { id, new, counts }
        })
        .await
    }

    async fn move_money(
        &self,
        user: UserId,
        goal: GoalId,
        attempt: Attempt<MoveIds, NewMove>,
        at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError> {
        let Attempt {
            id: ids,
            sent,
            judged,
        } = attempt;
        let tried = (sent, judged);
        let both = [ids.from(), ids.to()];
        self.record(user, goal, &both, tried, at, |new, counts| Write::Move {
            ids,
            new,
            counts,
        })
        .await
    }

    async fn delete_contribution(
        &self,
        user: UserId,
        goal: GoalId,
        id: ContributionId,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        // Found before the step, since both halves are claimed before anything else is held. A move
        // is never edited, so they are the same two inside it, or gone.
        let ids = self.halves(user, goal, id).await?;
        let mut step = deleting(&self.pool, user, RecordKind::Contribution, &ids, at).await?;
        let counts = locked_counts(&mut step, user).await?;
        let before = locked_goal(&mut step, user, goal).await?;
        let rows = contributions_among(&mut step, user, goal, &ids).await?;
        // Another deletion went first. The dropped step leaves the claims as that one did.
        if rows.len() < ids.len() {
            return Err(GoalsError::ContributionNotFound);
        }
        let write = Write::Delete {
            rows: &rows,
            active_goals: counts.active,
        };
        store(step, user, before, write, at).await
    }

    async fn contributions(
        &self,
        user: UserId,
        goal: GoalId,
        limit: PageLimit,
        after: Option<ContributionKey>,
    ) -> Result<Page<Contribution>, GoalsError> {
        // One statement finds the goal and reads its page, so the join is an outer one: a goal with
        // no contribution to give answers a row of nulls, and no row means there is none.
        let read = sqlx::query_as!(
            FoundRow,
            r#"SELECT c.id AS "id?", c.goal_id AS "goal_id?", c.kind AS "kind?",
                      c.amount AS "amount?", c.account_id AS "account_id?",
                      c.investment_id AS "investment_id?", c.place_amount AS "place_amount?",
                      c.move_id AS "move_id?", c.occurred_at AS "occurred_at?",
                      c.created_at AS "created_at?"
               FROM barras.goals g
               LEFT JOIN LATERAL (
                   SELECT id, goal_id, kind, amount, account_id, investment_id, place_amount,
                          move_id, occurred_at, created_at
                   FROM barras.goal_contributions
                   WHERE goal_id = g.id
                     AND (occurred_at, id)
                         < (COALESCE($3, 'infinity'::timestamptz),
                            COALESCE($4, 'ffffffff-ffff-ffff-ffff-ffffffffffff'::uuid))
                   ORDER BY occurred_at DESC, id DESC
                   LIMIT $5
               ) c ON true
               WHERE g.id = $1 AND g.user_id = $2
               ORDER BY c.occurred_at DESC, c.id DESC"#,
            goal.as_uuid(),
            user.as_uuid(),
            after.map(ContributionKey::occurred_at),
            after.map(|after| after.id().as_uuid()),
            i64::from(limit.get()) + 1,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        if read.is_empty() {
            return Err(GoalsError::GoalNotFound);
        }
        let contributions = read
            .into_iter()
            .filter_map(FoundRow::contribution)
            .map(Contribution::try_from)
            .collect::<Result<_, _>>()?;
        Ok(page_of(contributions, limit)?)
    }
}

/// Orders the person's goals until the step ends, then counts them: of two writes at once that would
/// each leave one more active, the second counts what the first left.
async fn locked_counts(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<GoalCounts, GoalsError> {
    lock_person(connection, Namespace::Goals, user)
        .await
        .map_err(database)?;
    let counts = sqlx::query!(
        r#"SELECT count(*) AS "all!",
                  count(*) FILTER (WHERE achieved_at IS NULL AND closed_at IS NULL) AS "active!"
           FROM barras.goals WHERE user_id = $1"#,
        user.as_uuid(),
    )
    .fetch_one(connection)
    .await
    .map_err(database)?;
    let count = |count| usize::try_from(count).map_err(|_| unreadable(GOALS));
    Ok(GoalCounts {
        active: count(counts.active)?,
        all: count(counts.all)?,
    })
}

/// How many contributions the person keeps, over every goal, with no lock of theirs: a few at once
/// may pass the limit by a few (BAR-51 plan R9).
async fn kept(connection: &mut PgConnection, user: UserId) -> Result<usize, GoalsError> {
    let kept = sqlx::query_scalar!(
        r#"SELECT count(*) AS "kept!"
           FROM barras.goals g
           JOIN barras.goal_contributions c ON c.goal_id = g.id
           WHERE g.user_id = $1"#,
        user.as_uuid(),
    )
    .fetch_one(connection)
    .await
    .map_err(database)?;
    usize::try_from(kept).map_err(|_| unreadable(CONTRIBUTIONS))
}

/// The person's goal `id`, its row locked until the step ends, with what it has in each place: every
/// write of its contributions holds that row first, so none changes them meanwhile.
async fn locked_goal(
    connection: &mut PgConnection,
    user: UserId,
    id: GoalId,
) -> Result<SavedGoal, GoalsError> {
    let row = sqlx::query_as!(
        GoalRow,
        "SELECT id, name, target, currency, due_on, achieved_at, achieved_by_hand, closed_at, \
                created_at, updated_at \
         FROM barras.goals \
         WHERE id = $1 AND user_id = $2 \
         FOR UPDATE",
        id.as_uuid(),
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    saved(connection, user, row).await
}

/// The goal of a row that was looked for, with what it has in each place.
async fn saved(
    connection: &mut PgConnection,
    user: UserId,
    row: Option<GoalRow>,
) -> Result<SavedGoal, GoalsError> {
    let goal = Goal::try_from(row.ok_or(GoalsError::GoalNotFound)?)?;
    let saved = with_held(connection, user, vec![goal]).await?;
    saved.into_iter().next().ok_or(GoalsError::GoalNotFound)
}

/// The contributions of the person's goal, locked, among `ids`.
async fn contributions_among(
    connection: &mut PgConnection,
    user: UserId,
    goal: GoalId,
    ids: &[Uuid],
) -> Result<Vec<Contribution>, GoalsError> {
    let rows = sqlx::query_as!(
        ContributionRow,
        "SELECT id, goal_id, kind, amount, account_id, investment_id, place_amount, move_id, \
                occurred_at, created_at \
         FROM barras.goal_contributions \
         WHERE id = ANY($1) AND goal_id = $2 AND user_id = $3",
        ids,
        goal.as_uuid(),
        user.as_uuid(),
    )
    .fetch_all(connection)
    .await
    .map_err(database)?;
    rows.into_iter().map(Contribution::try_from).collect()
}

/// Ends the step with what `write` makes of the person's goal, locked, which was `before`, and
/// answers the goal as stored. A refusal drops the step, which has then written nothing.
async fn store(
    mut step: Step,
    user: UserId,
    before: SavedGoal,
    write: Write<'_>,
    at: OffsetDateTime,
) -> Result<SavedGoal, GoalsError> {
    let goal = before.goal.clone();
    let written = ledger::apply(before, write, at)?;
    if let Write::Delete { rows, .. } = write {
        delete_contributions(&mut step, user, rows).await?;
    }
    hold_places(&mut step, user, &written.rows).await?;
    for row in written.rows {
        insert_contribution(&mut step, user, row).await?;
    }
    let mut saved = written.saved;
    if saved.goal != goal {
        saved.goal = update_goal(&mut step, user, saved.goal).await?;
    }
    step.commit().await.map_err(database)?;
    Ok(saved)
}

/// Holds the places that `rows` name until the step ends, archived or not, in the order in which every
/// write of capital's takes them: the investments by id, then the accounts by id. The keys of the
/// contributions would hold them in the order of the inserts.
async fn hold_places(
    connection: &mut PgConnection,
    user: UserId,
    rows: &[Contribution],
) -> Result<(), GoalsError> {
    let mut places: Vec<PlaceId> = rows.iter().map(|row| row.place).collect();
    places.sort_unstable_by_key(|place| (matches!(place, PlaceId::Account(_)), *place));
    for place in places {
        let held = match place {
            PlaceId::Account(id) => {
                sqlx::query_scalar!(
                    "SELECT id FROM barras.accounts WHERE id = $1 AND user_id = $2 FOR KEY SHARE",
                    id.as_uuid(),
                    user.as_uuid(),
                )
                .fetch_optional(&mut *connection)
                .await
            }
            PlaceId::Investment(id) => sqlx::query_scalar!(
                "SELECT id FROM barras.investments WHERE id = $1 AND user_id = $2 FOR KEY SHARE",
                id.as_uuid(),
                user.as_uuid(),
            )
            .fetch_optional(&mut *connection)
            .await,
        };
        held.map_err(database)?.ok_or(GoalsError::PlaceNotFound)?;
    }
    Ok(())
}

async fn insert_goal(
    connection: &mut PgConnection,
    user: UserId,
    goal: Goal,
) -> Result<Goal, GoalsError> {
    let row = GoalRow::from(goal);
    let stored = sqlx::query_as!(
        GoalRow,
        "INSERT INTO barras.goals \
             (id, user_id, name, target, currency, due_on, achieved_at, achieved_by_hand, \
              closed_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
         ON CONFLICT (id) DO NOTHING \
         RETURNING id, name, target, currency, due_on, achieved_at, achieved_by_hand, closed_at, \
                   created_at, updated_at",
        row.id,
        user.as_uuid(),
        row.name,
        row.target,
        row.currency,
        row.due_on,
        row.achieved_at,
        row.achieved_by_hand,
        row.closed_at,
        row.created_at,
        row.updated_at,
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    // A goal with no claim, as a seed's, holds its id.
    stored.ok_or(GoalsError::RecordIdTaken)?.try_into()
}

/// Writes all of a goal that a write may change, and answers it as stored.
async fn update_goal(
    connection: &mut PgConnection,
    user: UserId,
    goal: Goal,
) -> Result<Goal, GoalsError> {
    let row = GoalRow::from(goal);
    let stored = sqlx::query_as!(
        GoalRow,
        "UPDATE barras.goals \
         SET name = $3, target = $4, due_on = $5, achieved_at = $6, achieved_by_hand = $7, \
             closed_at = $8, updated_at = $9 \
         WHERE id = $1 AND user_id = $2 \
         RETURNING id, name, target, currency, due_on, achieved_at, achieved_by_hand, closed_at, \
                   created_at, updated_at",
        row.id,
        user.as_uuid(),
        row.name,
        row.target,
        row.due_on,
        row.achieved_at,
        row.achieved_by_hand,
        row.closed_at,
        row.updated_at,
    )
    .fetch_one(connection)
    .await
    .map_err(database)?;
    stored.try_into()
}

async fn insert_contribution(
    connection: &mut PgConnection,
    user: UserId,
    contribution: Contribution,
) -> Result<(), GoalsError> {
    let row = ContributionRow::from(contribution);
    let stored = sqlx::query!(
        "INSERT INTO barras.goal_contributions \
             (id, user_id, goal_id, kind, amount, account_id, investment_id, place_amount, move_id, \
              occurred_at, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
         ON CONFLICT (id) DO NOTHING",
        row.id,
        user.as_uuid(),
        row.goal_id,
        row.kind,
        row.amount,
        row.account_id,
        row.investment_id,
        row.place_amount,
        row.move_id,
        row.occurred_at,
        row.created_at,
    )
    .execute(connection)
    .await
    .map_err(database)?;
    // A contribution with no claim, as a seed's, holds its id.
    if stored.rows_affected() == 0 {
        return Err(GoalsError::RecordIdTaken);
    }
    Ok(())
}

async fn delete_contributions(
    connection: &mut PgConnection,
    user: UserId,
    rows: &[Contribution],
) -> Result<(), GoalsError> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id.as_uuid()).collect();
    sqlx::query!(
        "DELETE FROM barras.goal_contributions WHERE id = ANY($1) AND user_id = $2",
        &ids,
        user.as_uuid(),
    )
    .execute(connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// What the statement of the list answers: a contribution of the goal it found, or nulls when the goal
/// has none to give.
struct FoundRow {
    id: Option<Uuid>,
    goal_id: Option<Uuid>,
    kind: Option<String>,
    amount: Option<Decimal>,
    account_id: Option<Uuid>,
    investment_id: Option<Uuid>,
    place_amount: Option<Decimal>,
    move_id: Option<Uuid>,
    occurred_at: Option<OffsetDateTime>,
    created_at: Option<OffsetDateTime>,
}

impl FoundRow {
    fn contribution(self) -> Option<ContributionRow> {
        Some(ContributionRow {
            id: self.id?,
            goal_id: self.goal_id?,
            kind: self.kind?,
            amount: self.amount?,
            account_id: self.account_id,
            investment_id: self.investment_id,
            place_amount: self.place_amount,
            move_id: self.move_id,
            occurred_at: self.occurred_at?,
            created_at: self.created_at?,
        })
    }
}
