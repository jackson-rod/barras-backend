//! `EditGoal`: another name, target and date for a goal (BAR-50 spec §3.2, §3.5).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::application::services::Measuring;
use crate::domain::errors::GoalsError;
use crate::domain::goal::{GoalChange, GoalId};
use crate::domain::measured::MeasuredGoal;
use crate::ports::{GoalStore, Person, Places};

/// The goal and all it is to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditGoalInput {
    pub user: UserId,
    pub id: GoalId,
    pub change: GoalChange,
}

/// Changes a goal, which the new target may achieve or make active again, and answers it.
pub struct EditGoal {
    pub goals: Arc<dyn GoalStore>,
    pub places: Arc<dyn Places>,
    pub person: Arc<dyn Person>,
    pub clock: Arc<dyn Clock>,
}

impl EditGoal {
    pub async fn execute(&self, input: EditGoalInput) -> Result<MeasuredGoal, GoalsError> {
        let EditGoalInput { user, id, change } = input;
        let now = self.clock.now();
        let measuring = Measuring {
            goals: &*self.goals,
            places: &*self.places,
            user,
        };
        let today = measuring.today(&*self.person, now).await?;
        let saved = self.goals.edit(user, id, change, today, now).await?;
        measuring.one(saved, today).await
    }
}

#[cfg(test)]
mod tests {
    use time::Date;
    use time::macros::date;

    use super::*;
    use crate::application::tests::{add, assert_code, assert_unavailable, goal_of, made, place};
    use crate::domain::amount::tests::{amount, figure};
    use crate::domain::goal::GoalState;
    use crate::domain::name::GoalName;
    use crate::testing::Fakes;

    fn input(user: UserId, id: GoalId, target: &str, due_on: Option<Date>) -> EditGoalInput {
        let change = GoalChange {
            name: GoalName::parse("Casa").unwrap(),
            target: amount(target),
            due_on,
        };
        EditGoalInput { user, id, change }
    }

    #[tokio::test]
    async fn an_edit_is_kept_and_measured_against_the_new_target_and_date() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        add(&fakes, user, id, place(&fakes, user), "50").await;
        let edit = input(user, id, "250", Some(date!(2027 - 01 - 10)));
        let edited = fakes.edit_goal().execute(edit).await.unwrap();
        assert_eq!(edited.goal.name.as_str(), "Casa");
        assert_eq!(edited.progress.percent, figure("20"));
        assert_eq!(edited.progress.monthly, Some(figure("100")));
        assert_eq!(goal_of(&fakes, user, id).await, edited);
    }

    #[tokio::test]
    async fn an_achieved_goal_is_not_made_active_past_the_50() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        fakes.achieve_goal().execute(user, id).await.unwrap();
        for _ in 0..50 {
            made(&fakes, user, "100").await;
        }
        let refused = fakes
            .edit_goal()
            .execute(input(user, id, "101", None))
            .await;
        assert_code(refused, "GOAL_LIMIT_REACHED");
        assert_eq!(
            goal_of(&fakes, user, id).await.goal.state(),
            GoalState::Achieved
        );
    }

    #[tokio::test]
    async fn a_refused_edit_changes_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let before = goal_of(&fakes, user, id).await;
        let edit = fakes.edit_goal();
        let today = input(user, id, "50", Some(date!(2026 - 12 - 25)));
        assert_code(edit.execute(today).await, "GOAL_DATE_NOT_VALID");
        let another = input(UserId::generate(), id, "50", None);
        assert_code(edit.execute(another).await, "GOAL_NOT_FOUND");
        fakes.person.outage.set(true);
        assert_unavailable(edit.execute(input(user, id, "50", None)).await);
        fakes.person.outage.set(false);
        assert_eq!(goal_of(&fakes, user, id).await, before);
        fakes.close_goal().execute(user, id).await.unwrap();
        assert_code(
            edit.execute(input(user, id, "50", None)).await,
            "GOAL_CLOSED",
        );
    }
}
