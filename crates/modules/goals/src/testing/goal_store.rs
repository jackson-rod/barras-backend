//! The fake of `GoalStore`.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::claim::{ClaimId, FakeClaims};
use barras_kernel::record_key::{Keyed, RecordId, RecordKey, page_of};
use barras_kernel::{Currency, Figure, Page, PageLimit, TimeZone, UserId, bogota_date};
use rust_decimal::Decimal;
use time::{Date, Duration, OffsetDateTime};

use super::{Outage, lock};
use crate::domain::claim::{Attempt, Claimable, Content, Made};
use crate::domain::contribution::{
    Contribution, ContributionId, ContributionKey, ContributionKind, MoveIds, NewContribution,
    NewMove,
};
use crate::domain::errors::GoalsError;
use crate::domain::goal::{Goal, GoalChange, GoalId, GoalKey, GoalState, NewGoal};
use crate::domain::held::{Held, SavedGoal};
use crate::domain::ledger::{self, Write};
use crate::domain::limits::{ContributionCounts, GoalCounts};
use crate::domain::place::{PlaceId, SetAside};
use crate::domain::summary::ActiveGoals;
use crate::ports::GoalStore;

/// The one zone the fake knows besides Bogotá's, nine hours ahead of UTC. Any other is read as
/// Bogotá's.
pub const TOKYO: &str = "Asia/Tokyo";

/// The tables, each row with its person.
#[derive(Debug, Default)]
struct Rows {
    goals: Vec<(UserId, Goal)>,
    contributions: Vec<(UserId, Contribution)>,
}

/// Every person's goals and contributions.
#[derive(Debug, Default)]
pub struct FakeGoalStore {
    rows: Mutex<Rows>,
    /// Those of every store, which a test may share with capital's.
    pub claims: Arc<FakeClaims>,
    pub outage: Outage,
}

impl Rows {
    fn goals_of(&self, user: UserId) -> impl Iterator<Item = &Goal> {
        let own = self.goals.iter().filter(move |(owner, _)| *owner == user);
        own.map(|(_, goal)| goal)
    }

    fn contributions_of(&self, goal: GoalId) -> impl Iterator<Item = &Contribution> {
        let rows = self.contributions.iter().map(|(_, row)| row);
        rows.filter(move |row| row.goal == goal)
    }

    /// The goal with what its contributions add up to, as the store's grouped query does.
    fn saved(&self, goal: &Goal) -> Result<SavedGoal, GoalsError> {
        let mut sums: BTreeMap<PlaceId, (Decimal, Decimal)> = BTreeMap::new();
        for row in self.contributions_of(goal.id) {
            let sign = match row.kind {
                ContributionKind::Add => Decimal::ONE,
                ContributionKind::TakeBack => Decimal::NEGATIVE_ONE,
            };
            let (amount, in_place) = sums.entry(row.place).or_default();
            *amount += sign * row.amount.amount();
            *in_place += sign * row.in_place().amount();
        }
        let held = sums.into_iter();
        let held = held.map(|(place, (amount, in_place))| Held::of(place, amount, in_place));
        Ok(SavedGoal {
            goal: goal.clone(),
            held: held
                .filter_map(Result::transpose)
                .collect::<Result<_, _>>()?,
        })
    }

    fn find(&self, user: UserId, id: GoalId) -> Result<SavedGoal, GoalsError> {
        let goal = self.goals_of(user).find(|goal| goal.id == id);
        self.saved(goal.ok_or(GoalsError::GoalNotFound)?)
    }

    fn active_goals(&self, user: UserId) -> usize {
        let active = self.goals_of(user);
        active
            .filter(|goal| goal.state() == GoalState::Active)
            .count()
    }

    /// Writes what the ledger says of the person's goal, or nothing when it refuses.
    fn write(
        &mut self,
        user: UserId,
        id: GoalId,
        write: Write<'_>,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        let written = ledger::apply(self.find(user, id)?, write, at)?;
        if let Write::Delete { rows, .. } = write {
            self.contributions.retain(|(_, kept)| !rows.contains(kept));
        }
        let made = written.rows.into_iter().map(|row| (user, row));
        self.contributions.extend(made);
        self.goals.retain(|(_, goal)| goal.id != id);
        self.goals.push((user, written.saved.goal.clone()));
        Ok(written.saved)
    }
}

/// The page of the records from where `after` ends, newest first.
fn page<T: Keyed<Id>, Id: RecordId + Ord>(
    records: impl Iterator<Item = T>,
    limit: PageLimit,
    after: Option<RecordKey<Id>>,
) -> Result<Page<T>, GoalsError> {
    let mut read: Vec<T> = records
        .filter(|record| after.is_none_or(|after| record.key() < after))
        .collect();
    read.sort_by_key(|record| Reverse(record.key()));
    read.truncate(limit.get() as usize + 1);
    Ok(page_of(read, limit)?)
}

impl FakeGoalStore {
    /// Gives its person `count` more contributions like the one kept under `id`, which they share.
    pub fn repeat_contribution(&self, id: ContributionId, count: usize) {
        let mut rows = lock(&self.rows);
        let kept = rows.contributions.iter().find(|(_, row)| row.id == id);
        let more: Vec<_> = kept.into_iter().cycle().take(count).cloned().collect();
        rows.contributions.extend(more);
    }

    /// Records under `ids` what `write` says of the person's goal, once.
    fn record<T>(
        &self,
        user: UserId,
        goal: GoalId,
        ids: &[ContributionId],
        (sent, judged): (Content, Result<T, GoalsError>),
        at: OffsetDateTime,
        write: impl FnOnce(&T, ContributionCounts) -> Write<'_>,
    ) -> Result<Made<SavedGoal>, GoalsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let ids: Vec<ClaimId> = ids.iter().map(|id| id.claim()).collect();
        let tries: Vec<(ClaimId, &Content)> = ids.iter().map(|id| (*id, &sent)).collect();
        if self.claims.are_repeats(user, &tries)? {
            return rows.find(user, goal).map(Made::Repeat);
        }
        let new = judged?;
        let own = rows
            .contributions
            .iter()
            .filter(|(owner, _)| *owner == user);
        let counts = ContributionCounts {
            kept: own.count(),
            deleted: self.claims.deleted(user, at),
        };
        let saved = rows.write(user, goal, write(&new, counts), at)?;
        for id in ids {
            self.claims.keep(user, id, sent.clone());
        }
        Ok(Made::First(saved))
    }
}

#[async_trait]
impl GoalStore for FakeGoalStore {
    async fn day_in(&self, zone: &TimeZone, at: OffsetDateTime) -> Result<Date, GoalsError> {
        self.outage.check()?;
        Ok(if zone.as_str() == TOKYO {
            (at + Duration::hours(9)).date()
        } else {
            bogota_date(at)
        })
    }

    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<GoalId, NewGoal>,
        at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let claim = attempt.id.claim();
        if self.claims.is_repeat(user, claim, &attempt.sent)? {
            return rows.find(user, attempt.id).map(Made::Repeat);
        }
        let new = attempt.judged?;
        let counts = GoalCounts {
            active: rows.active_goals(user),
            all: rows.goals_of(user).count(),
        };
        let goal = ledger::open(attempt.id, new, counts, at)?;
        rows.goals.push((user, goal.clone()));
        self.claims.keep(user, claim, attempt.sent);
        Ok(Made::First(SavedGoal { goal, held: vec![] }))
    }

    async fn find(&self, user: UserId, id: GoalId) -> Result<SavedGoal, GoalsError> {
        self.outage.check()?;
        lock(&self.rows).find(user, id)
    }

    async fn list(
        &self,
        user: UserId,
        state: GoalState,
        limit: PageLimit,
        after: Option<GoalKey>,
    ) -> Result<Page<SavedGoal>, GoalsError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        let goals = rows.goals_of(user).filter(|goal| goal.state() == state);
        let saved: Vec<SavedGoal> = goals
            .map(|goal| rows.saved(goal))
            .collect::<Result<_, _>>()?;
        page(saved.into_iter(), limit, after)
    }

    async fn active(&self, user: UserId) -> Result<Vec<ActiveGoals>, GoalsError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        let active = rows.goals_of(user);
        let active = active.filter(|goal| goal.state() == GoalState::Active);
        let mut sums: Vec<ActiveGoals> = vec![];
        for goal in active {
            let saved = rows.saved(goal)?.saved();
            let row = |currency: Currency| ActiveGoals {
                currency,
                count: 0,
                saved: Figure::ZERO,
                targets: Figure::ZERO,
            };
            let index = sums.iter().position(|sum| sum.currency == goal.currency);
            let mut sum = index.map_or_else(|| row(goal.currency), |index| sums.remove(index));
            sum.count += 1;
            sum.saved = sum.saved.checked_add(saved)?;
            sum.targets = sum.targets.checked_add(goal.target.into())?;
            sums.push(sum);
        }
        sums.sort_by(|one, other| one.currency.as_str().cmp(other.currency.as_str()));
        Ok(sums)
    }

    async fn set_aside(
        &self,
        user: UserId,
        places: &[PlaceId],
    ) -> Result<Vec<SetAside>, GoalsError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        let mut sums: BTreeMap<PlaceId, Figure> = BTreeMap::new();
        for goal in rows.goals_of(user) {
            if goal.state() == GoalState::Closed {
                continue;
            }
            for held in rows.saved(goal)?.held {
                let sum = sums.entry(held.place).or_insert(Figure::ZERO);
                *sum = sum.checked_add(held.in_place.into())?;
            }
        }
        let asked = sums.into_iter().filter(|(place, _)| places.contains(place));
        Ok(asked
            .map(|(place, amount)| SetAside { place, amount })
            .collect())
    }

    async fn edit(
        &self,
        user: UserId,
        id: GoalId,
        change: GoalChange,
        today: Date,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let write = Write::Edit {
            change: &change,
            today,
            active_goals: rows.active_goals(user),
        };
        rows.write(user, id, write, at)
    }

    async fn achieve(
        &self,
        user: UserId,
        id: GoalId,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        self.outage.check()?;
        lock(&self.rows).write(user, id, Write::Achieve, at)
    }

    async fn close(&self, user: UserId, id: GoalId, at: OffsetDateTime) -> Result<(), GoalsError> {
        self.outage.check()?;
        lock(&self.rows).write(user, id, Write::Close, at).map(drop)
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
    }

    async fn delete_contribution(
        &self,
        user: UserId,
        goal: GoalId,
        id: ContributionId,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        rows.find(user, goal)?;
        let named = rows.contributions_of(goal).find(|row| row.id == id);
        let move_id = named.ok_or(GoalsError::ContributionNotFound)?.move_id;
        let undone = rows.contributions_of(goal);
        let undone: Vec<Contribution> = undone
            .filter(|row| row.id == id || (move_id.is_some() && row.move_id == move_id))
            .cloned()
            .collect();
        let write = Write::Delete {
            rows: &undone,
            active_goals: rows.active_goals(user),
        };
        let saved = rows.write(user, goal, write, at)?;
        for row in &undone {
            self.claims.delete(user, row.id.claim(), at);
        }
        Ok(saved)
    }

    async fn contributions(
        &self,
        user: UserId,
        goal: GoalId,
        limit: PageLimit,
        after: Option<ContributionKey>,
    ) -> Result<Page<Contribution>, GoalsError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        rows.find(user, goal)?;
        page(rows.contributions_of(goal).cloned(), limit, after)
    }
}
