//! `GetGoal`: one goal of a person's (BAR-50 spec §3.4).

use std::sync::Arc;

use barras_kernel::{Clock, UserId, both};

use crate::application::services::Measuring;
use crate::domain::errors::GoalsError;
use crate::domain::goal::GoalId;
use crate::domain::measured::MeasuredGoal;
use crate::ports::{GoalStore, Person, Places};

/// Answers a goal with its progress and where its money is, whatever its state.
pub struct GetGoal {
    pub goals: Arc<dyn GoalStore>,
    pub places: Arc<dyn Places>,
    pub person: Arc<dyn Person>,
    pub clock: Arc<dyn Clock>,
}

impl GetGoal {
    pub async fn execute(&self, user: UserId, id: GoalId) -> Result<MeasuredGoal, GoalsError> {
        let measuring = Measuring {
            goals: &*self.goals,
            places: &*self.places,
            user,
        };
        let (saved, today) = both(
            self.goals.find(user, id),
            measuring.today(&*self.person, self.clock.now()),
        )
        .await;
        measuring.one(saved?, today?).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{add, assert_code, assert_unavailable, goal_of, made, place};
    use crate::domain::amount::tests::figure;
    use crate::domain::goal::GoalState;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_goal_is_answered_with_what_it_has_and_whether_each_place_covers_it() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let bank = place(&fakes, user);
        let [one, other] = [
            made(&fakes, user, "100").await,
            made(&fakes, user, "100").await,
        ];
        add(&fakes, user, one, bank, "40").await;
        // The two together pass the 100 the account holds.
        add(&fakes, user, other, bank, "60.01").await;

        let goal = goal_of(&fakes, user, one).await;
        assert_eq!(goal.progress.saved, figure("40"));
        assert_eq!(goal.progress.percent, figure("40"));
        assert_eq!(goal.held_in[0].held.place, bank);
        assert!(!goal.held_in[0].is_covered);

        // A closed goal sets nothing aside any more, and is still read.
        fakes.close_goal().execute(user, other).await.unwrap();
        assert!(goal_of(&fakes, user, one).await.held_in[0].is_covered);
        let closed = goal_of(&fakes, user, other).await;
        assert_eq!(closed.goal.state(), GoalState::Closed);
        assert_eq!(closed.progress.saved, figure("60.01"));
    }

    #[tokio::test]
    async fn another_person_s_goal_is_not_found() {
        let fakes = Fakes::default();
        let id = made(&fakes, UserId::generate(), "100").await;
        let get = fakes.get_goal();
        let refused = get.execute(UserId::generate(), id).await;
        assert_code(refused, "GOAL_NOT_FOUND");
    }

    #[tokio::test]
    async fn an_outage_of_the_store_or_of_the_settings_is_unavailable() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        for outage in [&fakes.goals.outage, &fakes.person.outage] {
            outage.set(true);
            assert_unavailable(fakes.get_goal().execute(user, id).await);
            outage.set(false);
        }
    }
}
