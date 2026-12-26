//! `CloseGoal`: the person stops following a goal, for good (BAR-50 spec §3.5).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::GoalsError;
use crate::domain::goal::GoalId;
use crate::ports::GoalStore;

/// Closes a goal, whose money is no longer set aside. One closed already stays as the first time left
/// it.
pub struct CloseGoal {
    pub goals: Arc<dyn GoalStore>,
    pub clock: Arc<dyn Clock>,
}

impl CloseGoal {
    pub async fn execute(&self, user: UserId, id: GoalId) -> Result<(), GoalsError> {
        self.goals.close(user, id, self.clock.now()).await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;
    use crate::application::tests::{assert_code, assert_unavailable, goal_of, made};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_goal_is_closed_once() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let close = fakes.close_goal();
        close.execute(user, id).await.unwrap();
        let first = goal_of(&fakes, user, id).await;
        assert_eq!(first.goal.closed_at, Some(fakes.clock.now()));
        fakes.clock.advance(Duration::hours(1));
        close.execute(user, id).await.unwrap();
        assert_eq!(goal_of(&fakes, user, id).await, first);
    }

    #[tokio::test]
    async fn another_person_s_goal_is_not_found_and_an_outage_closes_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let close = fakes.close_goal();
        assert_code(
            close.execute(UserId::generate(), id).await,
            "GOAL_NOT_FOUND",
        );
        fakes.goals.outage.set(true);
        assert_unavailable(close.execute(user, id).await);
        fakes.goals.outage.set(false);
        assert_eq!(goal_of(&fakes, user, id).await.goal.closed_at, None);
    }
}
