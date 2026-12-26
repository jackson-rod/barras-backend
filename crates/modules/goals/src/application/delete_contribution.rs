//! `DeleteContribution`: a contribution undone, or a move whole (BAR-50 spec §3.3, §3.5).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::application::services::Measuring;
use crate::domain::contribution::ContributionId;
use crate::domain::errors::GoalsError;
use crate::domain::goal::GoalId;
use crate::domain::measured::MeasuredGoal;
use crate::ports::{GoalStore, Person, Places};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteContributionInput {
    pub user: UserId,
    pub goal: GoalId,
    pub id: ContributionId,
}

/// Deletes a contribution, with the other half when it is one of a move, and answers its goal as it
/// is now. No place matters to it: what is undone was there.
pub struct DeleteContribution {
    pub goals: Arc<dyn GoalStore>,
    pub places: Arc<dyn Places>,
    pub person: Arc<dyn Person>,
    pub clock: Arc<dyn Clock>,
}

impl DeleteContribution {
    pub async fn execute(
        &self,
        input: DeleteContributionInput,
    ) -> Result<MeasuredGoal, GoalsError> {
        let DeleteContributionInput { user, goal, id } = input;
        let now = self.clock.now();
        let measuring = Measuring {
            goals: &*self.goals,
            places: &*self.places,
            user,
        };
        let today = measuring.today(&*self.person, now).await?;
        // A deletion sent again finds nothing, so one that could not be answered is not made.
        measuring
            .can_answer(self.goals.find(user, goal).await?)
            .await?;
        let saved = self.goals.delete_contribution(user, goal, id, now).await?;
        measuring.one(saved, today).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{
        add, adding, assert_code, assert_unavailable, contributions_of, goal_of, made, moving,
        place,
    };
    use crate::domain::amount::tests::figure;
    use crate::domain::contribution::{ContributionKind, MoveIds};
    use crate::domain::goal::GoalState;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn an_undone_contribution_leaves_its_id_spent() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let goal = made(&fakes, user, "100").await;
        let added = adding(&fakes, user, goal, place(&fakes, user), "100");
        let record = fakes.record_contribution();
        record.execute(added.clone()).await.unwrap();
        let input = DeleteContributionInput {
            user,
            goal,
            id: added.id,
        };
        let delete = fakes.delete_contribution();
        let left = delete.execute(input).await.unwrap();
        assert_eq!(left.progress.saved, figure("0"));
        assert_eq!(left.goal.state(), GoalState::Active);
        assert_eq!(contributions_of(&fakes, user, goal).await, []);
        assert_code(delete.execute(input).await, "CONTRIBUTION_NOT_FOUND");
        assert_code(record.execute(added).await, "RECORD_DELETED");
    }

    #[tokio::test]
    async fn either_half_of_a_move_takes_the_other_with_it() {
        for half in [0, 1] {
            let fakes = Fakes::default();
            let user = UserId::generate();
            let goal = made(&fakes, user, "100").await;
            let places = (place(&fakes, user), place(&fakes, user));
            add(&fakes, user, goal, places.0, "50").await;
            let moved = moving(&fakes, user, goal, places, "10");
            fakes.move_money().execute(moved.clone()).await.unwrap();
            let id = [moved.ids.from(), moved.ids.to()][half];
            let input = DeleteContributionInput { user, goal, id };
            let left = fakes.delete_contribution().execute(input).await.unwrap();
            assert_eq!(left.held_in.len(), 1);
            assert_eq!(contributions_of(&fakes, user, goal).await.len(), 1);
            // One of its ids alone says so too.
            let mut mixed = moving(&fakes, user, goal, places, "10");
            mixed.ids = MoveIds::new(mixed.ids.from(), moved.ids.to()).unwrap();
            for again in [moved, mixed] {
                let again = fakes.move_money().execute(again).await;
                assert_code(again, "RECORD_DELETED");
            }
        }
    }

    #[tokio::test]
    async fn a_take_back_from_a_place_archived_since_is_undone() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let goal = made(&fakes, user, "100").await;
        let bank = place(&fakes, user);
        add(&fakes, user, goal, bank, "50").await;
        let mut back = adding(&fakes, user, goal, bank, "20");
        back.contribution.kind = ContributionKind::TakeBack;
        let id = back.id;
        fakes.record_contribution().execute(back).await.unwrap();
        fakes.places.change(bank, |place| place.is_archived = true);
        let input = DeleteContributionInput { user, goal, id };
        let left = fakes.delete_contribution().execute(input).await.unwrap();
        assert_eq!(left.progress.saved, figure("50"));
        assert!(!left.held_in[0].is_covered);
    }

    #[tokio::test]
    async fn what_may_not_be_undone_stays() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let goal = made(&fakes, user, "100").await;
        let elsewhere = made(&fakes, user, "100").await;
        let bank = place(&fakes, user);
        let added = adding(&fakes, user, goal, bank, "50");
        let record = fakes.record_contribution();
        record.execute(added.clone()).await.unwrap();
        let input = DeleteContributionInput {
            user,
            goal,
            id: added.id,
        };
        let delete = fakes.delete_contribution();
        let in_another = DeleteContributionInput {
            goal: elsewhere,
            ..input
        };
        assert_code(delete.execute(in_another).await, "CONTRIBUTION_NOT_FOUND");
        let another = DeleteContributionInput {
            user: UserId::generate(),
            ..input
        };
        assert_code(delete.execute(another).await, "GOAL_NOT_FOUND");
        for outage in [
            &fakes.person.outage,
            &fakes.places.outage,
            &fakes.goals.outage,
        ] {
            outage.set(true);
            assert_unavailable(delete.execute(input).await);
            outage.set(false);
        }
        let before = goal_of(&fakes, user, goal).await;
        assert_eq!(before.progress.saved, figure("50"));

        let mut back = adding(&fakes, user, goal, bank, "20");
        back.contribution.kind = ContributionKind::TakeBack;
        record.execute(back).await.unwrap();
        assert_code(delete.execute(input).await, "GOAL_MONEY_NOT_THERE");
        fakes.close_goal().execute(user, goal).await.unwrap();
        assert_code(delete.execute(input).await, "GOAL_CLOSED");
        assert_eq!(contributions_of(&fakes, user, goal).await.len(), 2);
    }
}
