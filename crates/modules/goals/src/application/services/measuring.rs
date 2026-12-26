//! `Measuring`: a goal as every answer shows it, from the store and the person's places (BAR-50 spec
//! §3.4; BAR-51 plan R10).

use std::collections::BTreeSet;

use barras_kernel::{UserId, both};
use time::{Date, OffsetDateTime};

use crate::domain::claim::Made;
use crate::domain::errors::GoalsError;
use crate::domain::held::SavedGoal;
use crate::domain::measured::MeasuredGoal;
use crate::domain::place::{Coverage, PlaceId};
use crate::ports::{GoalStore, Person, Places};

/// The ports that a goal is measured with, for one person.
pub(crate) struct Measuring<'a> {
    pub goals: &'a dyn GoalStore,
    pub places: &'a dyn Places,
    pub user: UserId,
}

impl Measuring<'_> {
    /// The person's day at `now`, in their time zone. The writes read it before they write, so that
    /// an outage of the settings leaves nothing behind an error.
    pub async fn today(
        &self,
        person: &dyn Person,
        now: OffsetDateTime,
    ) -> Result<Date, GoalsError> {
        let settings = person.of(self.user).await?;
        self.goals.day_in(&settings.zone, now).await
    }

    /// The goals with their progress on `today` and where their money is, by one read of the places
    /// for them all, and none when they hold nothing.
    pub async fn all(
        &self,
        saved: Vec<SavedGoal>,
        today: Date,
    ) -> Result<Vec<MeasuredGoal>, GoalsError> {
        let coverage = self.coverage(&saved).await?;
        let measured = saved.into_iter();
        measured
            .map(|saved| MeasuredGoal::of(saved, &coverage, today))
            .collect()
    }

    /// One goal, as `all` measures several.
    pub async fn one(&self, saved: SavedGoal, today: Date) -> Result<MeasuredGoal, GoalsError> {
        let coverage = self.coverage(std::slice::from_ref(&saved)).await?;
        MeasuredGoal::of(saved, &coverage, today)
    }

    /// Reads what an answer about the goal would, so that a write that cannot be sent again stops
    /// before it when the places cannot be read.
    pub async fn can_answer(&self, saved: SavedGoal) -> Result<(), GoalsError> {
        self.coverage(&[saved]).await.map(drop)
    }

    /// What a try answers, whichever made the record.
    pub async fn made(
        &self,
        made: Made<SavedGoal>,
        today: Date,
    ) -> Result<Made<MeasuredGoal>, GoalsError> {
        Ok(match made {
            Made::First(saved) => Made::First(self.one(saved, today).await?),
            Made::Repeat(saved) => Made::Repeat(self.one(saved, today).await?),
        })
    }

    async fn coverage(&self, saved: &[SavedGoal]) -> Result<Coverage, GoalsError> {
        let held = saved.iter().flat_map(|saved| &saved.held);
        let ids: BTreeSet<PlaceId> = held.map(|held| held.place).collect();
        if ids.is_empty() {
            return Ok(Coverage::default());
        }
        let ids: Vec<PlaceId> = ids.into_iter().collect();
        let (places, set_aside) = both(
            self.places.of(self.user, &ids),
            self.goals.set_aside(self.user, &ids),
        )
        .await;
        Ok(Coverage {
            places: places?,
            set_aside: set_aside?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{add, assert_unavailable, goal_of, made, place};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn goals_that_hold_nothing_ask_for_no_place() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let empty = made(&fakes, user, "100").await;
        let held = made(&fakes, user, "100").await;
        add(&fakes, user, held, place(&fakes, user), "10").await;
        fakes.places.outage.set(true);
        assert_eq!(goal_of(&fakes, user, empty).await.held_in, []);
        let get = fakes.get_goal();
        assert_unavailable(get.execute(user, held).await);
    }
}
