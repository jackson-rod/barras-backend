//! What a write makes of a goal and of what it has in each place, or why it is refused (BAR-50 spec
//! §3.2 to §3.5; BAR-51 plan R4). The store calls it inside its step, under the goal's lock, and the
//! fakes call the same functions (ADR-0039).

use barras_kernel::{Currency, Figure};
use rust_decimal::Decimal;
use time::{Date, OffsetDateTime};

use crate::domain::amount::Amount;
use crate::domain::contribution::{
    Contribution, ContributionDetails, ContributionId, ContributionKind, MoveIds, NewContribution,
    NewMove,
};
use crate::domain::errors::GoalsError;
use crate::domain::goal::{Achievement, Goal, GoalChange, GoalId, GoalState, NewGoal, may_be_due};
use crate::domain::held::{Held, SavedGoal};
use crate::domain::limits::{self, ContributionCounts, GoalCounts};
use crate::domain::place::PlaceId;

/// A write of a goal, with what judges it besides the goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write<'a> {
    /// Adds money, or takes it back.
    Contribute {
        id: ContributionId,
        new: &'a NewContribution,
        counts: ContributionCounts,
    },
    Move {
        ids: MoveIds,
        new: &'a NewMove,
        counts: ContributionCounts,
    },
    /// Deletes a contribution, or both halves of a move: the rows as they are stored.
    Delete {
        rows: &'a [Contribution],
        /// How many active goals the person has, which bounds one that becomes active again.
        active_goals: usize,
    },
    Edit {
        change: &'a GoalChange,
        /// The person's current day, in their time zone.
        today: Date,
        active_goals: usize,
    },
    /// The person says the goal is achieved.
    Achieve,
    Close,
}

/// What a write leaves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// The goal after it, with what it has in each place. The goal is equal to the one before when
    /// its own row does not change.
    pub saved: SavedGoal,
    /// The contributions to insert. A deletion has none: it removes those its `Write::Delete` names.
    pub rows: Vec<Contribution>,
}

/// What a contribution, made or undone, does to a place: below 0 when it takes from it.
struct Posting {
    place: PlaceId,
    amount: Decimal,
    in_place: Decimal,
}

/// The goal `new` makes at `at`, under `id`.
pub fn open(
    id: GoalId,
    new: NewGoal,
    goals: GoalCounts,
    at: OffsetDateTime,
) -> Result<Goal, GoalsError> {
    limits::may_open(goals)?;
    Ok(new.open(id, at))
}

/// What `write` leaves of the goal at `at`.
pub fn apply(
    before: SavedGoal,
    write: Write<'_>,
    at: OffsetDateTime,
) -> Result<Written, GoalsError> {
    if before.goal.state() == GoalState::Closed {
        return match write {
            Write::Close => Ok(unchanged(before)),
            _ => Err(GoalsError::GoalClosed),
        };
    }
    match write {
        Write::Contribute { id, new, counts } => contribute(before, id, new, counts, at),
        Write::Move { ids, new, counts } => relocate(before, ids, new, counts, at),
        Write::Delete { rows, active_goals } => delete(before, rows, active_goals, at),
        Write::Edit {
            change,
            today,
            active_goals,
        } => edit(before, change, today, active_goals, at),
        Write::Achieve => Ok(achieve(before, at)),
        Write::Close => Ok(close(before, at)),
    }
}

fn unchanged(saved: SavedGoal) -> Written {
    Written {
        saved,
        rows: vec![],
    }
}

fn contribute(
    before: SavedGoal,
    id: ContributionId,
    new: &NewContribution,
    counts: ContributionCounts,
    at: OffsetDateTime,
) -> Result<Written, GoalsError> {
    let is_add = new.details.kind == ContributionKind::Add;
    if is_add && before.goal.state() == GoalState::Achieved {
        return Err(GoalsError::GoalAchieved);
    }
    limits::may_contribute(counts, 1)?;
    let row = row(&before, id, new, at)?;
    record(before, vec![row], at)
}

fn relocate(
    before: SavedGoal,
    ids: MoveIds,
    new: &NewMove,
    counts: ContributionCounts,
    at: OffsetDateTime,
) -> Result<Written, GoalsError> {
    limits::may_contribute(counts, 2)?;
    let details = &new.details;
    let half =
        |id, kind, place, place_amount, place_currency| -> Result<Contribution, GoalsError> {
            let details = ContributionDetails {
                kind,
                amount: details.amount,
                place,
                place_amount,
                occurred_at: details.occurred_at,
            };
            let new = NewContribution {
                details,
                place_currency,
            };
            let row = row(&before, id, &new, at)?;
            Ok(Contribution {
                move_id: Some(ids.move_id()),
                ..row
            })
        };
    let rows = vec![
        half(
            ids.from(),
            ContributionKind::TakeBack,
            details.places.from(),
            details.from_amount,
            new.from_currency,
        )?,
        half(
            ids.to(),
            ContributionKind::Add,
            details.places.to(),
            details.to_amount,
            new.to_currency,
        )?,
    ];
    record(before, rows, at)
}

/// The goal once `rows` are kept.
fn record(
    mut before: SavedGoal,
    rows: Vec<Contribution>,
    at: OffsetDateTime,
) -> Result<Written, GoalsError> {
    before.held = post(before.held, rows.iter().map(done))?;
    reach(&mut before, at);
    Ok(Written {
        saved: before,
        rows,
    })
}

fn delete(
    mut before: SavedGoal,
    rows: &[Contribution],
    active_goals: usize,
    at: OffsetDateTime,
) -> Result<Written, GoalsError> {
    before.held = post(before.held, rows.iter().map(undone))?;
    // A move never changes what is saved, and what the person said by hand stands.
    let undoes_an_add = rows
        .iter()
        .any(|row| row.kind == ContributionKind::Add && row.move_id.is_none());
    let by_hand = before
        .goal
        .achieved
        .is_some_and(|achieved| achieved.by_hand);
    let is_short = before.saved() < Figure::from(before.goal.target);
    if undoes_an_add && !by_hand && is_short {
        reopen(&mut before.goal, active_goals, at)?;
    }
    reach(&mut before, at);
    Ok(unchanged(before))
}

fn edit(
    mut before: SavedGoal,
    change: &GoalChange,
    today: Date,
    active_goals: usize,
    at: OffsetDateTime,
) -> Result<Written, GoalsError> {
    let saved = before.saved();
    let goal = &mut before.goal;
    // One that has gone by may stay as it is.
    if change.due_on != goal.due_on {
        may_be_due(change.due_on, today)?;
    }
    let is_raised = change.target > goal.target;
    if is_raised && saved < Figure::from(change.target) {
        reopen(goal, active_goals, at)?;
    }
    goal.name = change.name.clone();
    goal.target = change.target;
    goal.due_on = change.due_on;
    goal.updated_at = at;
    reach(&mut before, at);
    Ok(unchanged(before))
}

fn achieve(mut before: SavedGoal, at: OffsetDateTime) -> Written {
    mark(&mut before.goal, true, at);
    unchanged(before)
}

fn close(mut before: SavedGoal, at: OffsetDateTime) -> Written {
    before.goal.closed_at = Some(at);
    before.goal.updated_at = at;
    unchanged(before)
}

/// Achieves the goal once what is saved reaches its target.
fn reach(saved: &mut SavedGoal, at: OffsetDateTime) {
    if saved.saved() >= Figure::from(saved.goal.target) {
        mark(&mut saved.goal, false, at);
    }
}

/// Marks an active goal as achieved. One that is already stays as the first time left it.
fn mark(goal: &mut Goal, by_hand: bool, at: OffsetDateTime) {
    if goal.achieved.is_none() {
        goal.achieved = Some(Achievement { at, by_hand });
        goal.updated_at = at;
    }
}

/// Makes an achieved goal active again, if the person may have one more.
fn reopen(goal: &mut Goal, active_goals: usize, at: OffsetDateTime) -> Result<(), GoalsError> {
    if goal.achieved.is_some() {
        limits::may_be_active(active_goals)?;
        goal.achieved = None;
        goal.updated_at = at;
    }
    Ok(())
}

/// The contribution to keep for `new`, with what it is in the place's currency.
fn row(
    before: &SavedGoal,
    id: ContributionId,
    new: &NewContribution,
    at: OffsetDateTime,
) -> Result<Contribution, GoalsError> {
    let details = &new.details;
    let written = converted(
        before.goal.currency,
        new.place_currency,
        details.place_amount,
    )?;
    let place_amount = match details.kind {
        ContributionKind::Add => written,
        ContributionKind::TakeBack => written.map(|written| taken(before, details, written)),
    };
    Ok(Contribution {
        id,
        goal: before.goal.id,
        kind: details.kind,
        amount: details.amount,
        place: details.place,
        place_amount,
        move_id: None,
        occurred_at: details.occurred_at,
        created_at: at,
    })
}

/// What the person wrote for the money in the place's currency, which they do between two currencies
/// and only then: Barras guesses no rate.
fn converted(
    goal: Currency,
    place: Currency,
    written: Option<Amount>,
) -> Result<Option<Amount>, GoalsError> {
    if written.is_some() == (goal != place) {
        Ok(written)
    } else {
        Err(GoalsError::ConvertedAmountNotValid)
    }
}

/// What a take-back takes in the place's currency: what was `written`, or all there is when it takes
/// all there is in the goal's, so that a rate that changed leaves nothing behind.
fn taken(before: &SavedGoal, details: &ContributionDetails, written: Amount) -> Amount {
    let mut held = before.held.iter();
    held.find(|held| held.place == details.place && held.amount == details.amount)
        .map_or(written, |held| held.in_place)
}

fn done(row: &Contribution) -> Posting {
    let (amount, in_place) = (row.amount.amount(), row.in_place().amount());
    let (amount, in_place) = match row.kind {
        ContributionKind::Add => (amount, in_place),
        ContributionKind::TakeBack => (-amount, -in_place),
    };
    Posting {
        place: row.place,
        amount,
        in_place,
    }
}

fn undone(row: &Contribution) -> Posting {
    let done = done(row);
    Posting {
        place: done.place,
        amount: -done.amount,
        in_place: -done.in_place,
    }
}

/// What the goal has in each place after `postings`, each of a place of its own.
fn post(
    mut held: Vec<Held>,
    postings: impl Iterator<Item = Posting>,
) -> Result<Vec<Held>, GoalsError> {
    let places = held.len();
    for posting in postings {
        let index = held.iter().position(|held| held.place == posting.place);
        let there = index.map(|index| held.swap_remove(index));
        let (amount, in_place) = there.map_or((Decimal::ZERO, Decimal::ZERO), |there| {
            (there.amount.amount(), there.in_place.amount())
        });
        // Each is under 10^18, and so is what is there: a `Decimal` adds them exactly.
        let after = Held::of(
            posting.place,
            amount + posting.amount,
            in_place + posting.in_place,
        )?;
        held.extend(after);
    }
    limits::may_be_in(places, held.len())?;
    // What is saved is an amount too, though no one place passes it.
    let saved: Decimal = held.iter().map(|held| held.amount.amount()).sum();
    if !saved.is_zero() {
        Amount::new(saved).map_err(|_| GoalsError::MoneyOutOfRange)?;
    }
    Ok(held)
}

#[cfg(test)]
mod tests;
