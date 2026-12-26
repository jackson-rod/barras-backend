//! `AchieveGoal`: the person says a goal is achieved, whatever is saved (BAR-50 spec §3.5).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::application::services::Measuring;
use crate::domain::errors::GoalsError;
use crate::domain::goal::GoalId;
use crate::domain::measured::MeasuredGoal;
use crate::ports::{GoalStore, Person, Places};

/// Marks a goal as achieved by hand. One achieved already answers as the first time left it.
pub struct AchieveGoal {
    pub goals: Arc<dyn GoalStore>,
    pub places: Arc<dyn Places>,
    pub person: Arc<dyn Person>,
    pub clock: Arc<dyn Clock>,
}

impl AchieveGoal {
    pub async fn execute(&self, user: UserId, id: GoalId) -> Result<MeasuredGoal, GoalsError> {
        let now = self.clock.now();
        let measuring = Measuring {
            goals: &*self.goals,
            places: &*self.places,
            user,
        };
        let today = measuring.today(&*self.person, now).await?;
        let saved = self.goals.achieve(user, id, now).await?;
        measuring.one(saved, today).await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;
    use crate::application::tests::{assert_code, assert_unavailable, goal_of, made};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_goal_is_achieved_by_hand_once() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        fakes.clock.advance(Duration::hours(3));
        let achieve = fakes.achieve_goal();
        let first = achieve.execute(user, id).await.unwrap();
        assert!(first.goal.achieved.is_some_and(|achieved| achieved.by_hand));
        assert_eq!(first.goal.took(), Some(Duration::hours(3)));
        fakes.clock.advance(Duration::hours(1));
        assert_eq!(achieve.execute(user, id).await.unwrap(), first);
        assert_eq!(goal_of(&fakes, user, id).await, first);
    }

    #[tokio::test]
    async fn a_closed_goal_and_another_person_s_are_refused_and_an_outage_achieves_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let achieve = fakes.achieve_goal();
        assert_code(
            achieve.execute(UserId::generate(), id).await,
            "GOAL_NOT_FOUND",
        );
        for outage in [&fakes.person.outage, &fakes.goals.outage] {
            outage.set(true);
            assert_unavailable(achieve.execute(user, id).await);
            outage.set(false);
        }
        assert_eq!(goal_of(&fakes, user, id).await.goal.achieved, None);
        fakes.close_goal().execute(user, id).await.unwrap();
        assert_code(achieve.execute(user, id).await, "GOAL_CLOSED");
    }
}
