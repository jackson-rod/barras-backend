//! `CreateGoal`: something a person starts to save for (BAR-50 spec §3.2, §3.7).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::application::services::Measuring;
use crate::domain::claim::{Attempt, Made, may_be_new};
use crate::domain::content;
use crate::domain::errors::GoalsError;
use crate::domain::goal::{GoalId, NewGoal, may_be_due};
use crate::domain::measured::MeasuredGoal;
use crate::ports::{GoalStore, Person, Places};

/// The goal to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateGoalInput {
    pub user: UserId,
    /// The one the app gave it, the same on every try.
    pub id: GoalId,
    pub goal: NewGoal,
}

/// Makes a goal of the person's once, however many times it is sent under its id, and answers it as
/// it is now.
pub struct CreateGoal {
    pub goals: Arc<dyn GoalStore>,
    pub places: Arc<dyn Places>,
    pub person: Arc<dyn Person>,
    pub clock: Arc<dyn Clock>,
}

impl CreateGoal {
    pub async fn execute(&self, input: CreateGoalInput) -> Result<Made<MeasuredGoal>, GoalsError> {
        let CreateGoalInput { user, id, goal } = input;
        let now = self.clock.now();
        let measuring = Measuring {
            goals: &*self.goals,
            places: &*self.places,
            user,
        };
        let today = measuring.today(&*self.person, now).await?;
        let attempt = Attempt {
            id,
            sent: content::of_goal(&goal),
            // For the store to refuse with, once it knows that no earlier try made the goal.
            judged: may_be_new(id, now)
                .and_then(|()| may_be_due(goal.due_on, today))
                .map(|()| goal),
        };
        let made = self.goals.create(user, attempt, now).await?;
        measuring.made(made, today).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::TimeZone;
    use time::Duration;
    use time::macros::date;

    use super::*;
    use crate::application::tests::{
        add, assert_code, assert_unavailable, goal_id, goal_of, made, place,
    };
    use crate::domain::goal::GoalState;
    use crate::domain::goal::tests::new_goal;
    use crate::testing::{Fakes, TOKYO};

    fn input(fakes: &Fakes, user: UserId) -> CreateGoalInput {
        CreateGoalInput {
            user,
            id: goal_id(fakes),
            goal: new_goal("100"),
        }
    }

    #[tokio::test]
    async fn a_goal_is_made_active_with_nothing_saved() {
        let fakes = Fakes::default();
        let input = input(&fakes, UserId::generate());
        let made = fakes.create_goal().execute(input.clone()).await.unwrap();
        let Made::First(goal) = made else {
            unreachable!("the first try")
        };
        assert_eq!(goal.goal, input.goal.open(input.id, fakes.clock.now()));
        assert_eq!(goal.held_in, []);
    }

    #[tokio::test]
    async fn a_repeat_answers_the_goal_as_it_is_now_whatever_refuses_a_first_try() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let mut input = input(&fakes, user);
        input.goal.due_on = Some(date!(2026 - 12 - 26));
        let create = fakes.create_goal();
        create.execute(input.clone()).await.unwrap();
        add(&fakes, user, input.id, place(&fakes, user), "100").await;
        // Its date is no longer to come, its id is too old, and the goal was achieved.
        fakes.clock.advance(Duration::days(100));
        let repeat = create.execute(input.clone()).await.unwrap();
        assert!(matches!(repeat, Made::Repeat(_)));
        let goal = repeat.into_record();
        assert_eq!(goal.goal.state(), GoalState::Achieved);
        assert_eq!(goal, goal_of(&fakes, user, input.id).await);

        let mut other = input.clone();
        other.goal.target = new_goal("101").target;
        assert_code(create.execute(other).await, "RECORD_ID_TAKEN");
        let another = CreateGoalInput {
            user: UserId::generate(),
            ..input
        };
        assert_code(create.execute(another).await, "RECORD_ID_TAKEN");
    }

    #[tokio::test]
    async fn the_date_is_after_today_in_the_person_s_time_zone() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        // It is the 26th in Tokyo already.
        let mut due = input(&fakes, user);
        due.goal.due_on = Some(date!(2026 - 12 - 26));
        fakes.person.change(user, |settings| {
            settings.zone = TimeZone::parse(TOKYO).unwrap();
        });
        let create = fakes.create_goal();
        assert_code(create.execute(due.clone()).await, "GOAL_DATE_NOT_VALID");
        due.goal.due_on = Some(date!(2026 - 12 - 27));
        create.execute(due).await.unwrap();
    }

    #[tokio::test]
    async fn an_id_of_more_than_90_days_is_refused() {
        let fakes = Fakes::default();
        let input = input(&fakes, UserId::generate());
        fakes.clock.advance(Duration::days(91));
        let refused = fakes.create_goal().execute(input).await;
        assert_code(refused, "VALIDATION_FAILED");
    }

    #[tokio::test]
    async fn the_51st_active_goal_is_refused_until_one_is_closed() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let first = made(&fakes, user, "100").await;
        for _ in 1..50 {
            made(&fakes, user, "100").await;
        }
        made(&fakes, UserId::generate(), "100").await;
        let input = input(&fakes, user);
        let create = fakes.create_goal();
        let refused = create.execute(input.clone()).await;
        assert_code(refused, "GOAL_LIMIT_REACHED");
        fakes.close_goal().execute(user, first).await.unwrap();
        // What was refused claimed nothing.
        let made = create.execute(input).await.unwrap();
        assert!(matches!(made, Made::First(_)));
    }

    #[tokio::test]
    async fn an_outage_makes_no_goal() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let input = input(&fakes, user);
        for outage in [&fakes.person.outage, &fakes.goals.outage] {
            outage.set(true);
            assert_unavailable(fakes.create_goal().execute(input.clone()).await);
            outage.set(false);
        }
        let refused = fakes.get_goal().execute(user, input.id).await;
        assert_code(refused, "GOAL_NOT_FOUND");
    }
}
