//! `GoalStore`, where a person's goals and their contributions are kept (BAR-50 spec §3.8, §3.10).

use async_trait::async_trait;
use barras_kernel::{Page, PageLimit, TimeZone, UserId};
use time::{Date, OffsetDateTime};

use crate::domain::claim::{Attempt, Made};
use crate::domain::contribution::{
    Contribution, ContributionId, ContributionKey, MoveIds, NewContribution, NewMove,
};
use crate::domain::errors::GoalsError;
use crate::domain::goal::{GoalChange, GoalId, GoalKey, GoalState, NewGoal};
use crate::domain::held::SavedGoal;
use crate::domain::place::{PlaceId, SetAside};
use crate::domain::summary::ActiveGoals;

/// A person's goals, with what each has in each place, and the calendar of the time zones, which the
/// database alone holds. Every method that takes the person's id reaches nothing of another's, and
/// every time it writes is the one it is given. A failure of the store is `Unavailable`.
///
/// Each write is one step, which decides by `domain::ledger` under the goal's lock. One that makes a
/// record looks at the claim of its id before anything else: a repeat answers the goal as it is now
/// and changes nothing, and only the first try meets what the attempt was `judged`, then
/// `GoalNotFound`, then the ledger's refusals.
#[async_trait]
pub trait GoalStore: Send + Sync {
    /// The day it is in `zone` at `at`.
    async fn day_in(&self, zone: &TimeZone, at: OffsetDateTime) -> Result<Date, GoalsError>;

    /// Makes the goal, by `ledger::open`.
    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<GoalId, NewGoal>,
        at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError>;

    /// `GoalNotFound` when the person has none of that id, here and in every method that takes one.
    async fn find(&self, user: UserId, id: GoalId) -> Result<SavedGoal, GoalsError>;

    /// The person's goals of a state, newest first, from where `after` ends.
    async fn list(
        &self,
        user: UserId,
        state: GoalState,
        limit: PageLimit,
        after: Option<GoalKey>,
    ) -> Result<Page<SavedGoal>, GoalsError>;

    /// The person's active goals added up, one row for each currency they have any in, in an order
    /// that is always the same.
    async fn active(&self, user: UserId) -> Result<Vec<ActiveGoals>, GoalsError>;

    /// What all the person's active and achieved goals have in each of `places`, as the last write
    /// left it. A place with nothing may be left out.
    async fn set_aside(
        &self,
        user: UserId,
        places: &[PlaceId],
    ) -> Result<Vec<SetAside>, GoalsError>;

    /// `Write::Edit`, with `today` the person's current day.
    async fn edit(
        &self,
        user: UserId,
        id: GoalId,
        change: GoalChange,
        today: Date,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError>;

    /// `Write::Achieve`.
    async fn achieve(
        &self,
        user: UserId,
        id: GoalId,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError>;

    /// `Write::Close`.
    async fn close(&self, user: UserId, id: GoalId, at: OffsetDateTime) -> Result<(), GoalsError>;

    /// `Write::Contribute`, to `goal`.
    async fn contribute(
        &self,
        user: UserId,
        goal: GoalId,
        attempt: Attempt<ContributionId, NewContribution>,
        at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError>;

    /// `Write::Move`, of `goal`, whose two ids are claimed together: a try is a repeat only when both
    /// are.
    async fn move_money(
        &self,
        user: UserId,
        goal: GoalId,
        attempt: Attempt<MoveIds, NewMove>,
        at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError>;

    /// `Write::Delete`, of the contribution of `goal`, and of the other half when it is one of a
    /// move. `ContributionNotFound` when the goal has none of that id.
    async fn delete_contribution(
        &self,
        user: UserId,
        goal: GoalId,
        id: ContributionId,
        at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError>;

    /// The contributions of `goal`, newest first, from where `after` ends.
    async fn contributions(
        &self,
        user: UserId,
        goal: GoalId,
        limit: PageLimit,
        after: Option<ContributionKey>,
    ) -> Result<Page<Contribution>, GoalsError>;
}
