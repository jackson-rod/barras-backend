//! `MoveMoney`: a goal's money moved from one place to another (BAR-50 spec §3.3, §3.7).

use std::sync::Arc;

use barras_kernel::record_date::recorded_at;
use barras_kernel::{Clock, UserId, both};
use time::OffsetDateTime;

use crate::application::services::Measuring;
use crate::domain::claim::{Attempt, Made, move_may_be_new};
use crate::domain::content;
use crate::domain::contribution::{MoveDetails, MoveIds, NewMove};
use crate::domain::errors::GoalsError;
use crate::domain::goal::GoalId;
use crate::domain::measured::MeasuredGoal;
use crate::domain::place::{Place, among};
use crate::ports::{GoalStore, Person, Places};

/// The move to record, at the instant the person says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveMoneyInput {
    pub user: UserId,
    pub goal: GoalId,
    /// Those the app gave its two contributions, the same on every try.
    pub ids: MoveIds,
    pub details: MoveDetails,
}

/// Records a move once, however many times it is sent under its ids, and answers its goal as it is
/// now. What is saved stays as it was.
pub struct MoveMoney {
    pub goals: Arc<dyn GoalStore>,
    pub places: Arc<dyn Places>,
    pub person: Arc<dyn Person>,
    pub clock: Arc<dyn Clock>,
}

impl MoveMoney {
    pub async fn execute(&self, input: MoveMoneyInput) -> Result<Made<MeasuredGoal>, GoalsError> {
        let MoveMoneyInput {
            user,
            goal,
            ids,
            details,
        } = input;
        let now = self.clock.now();
        let measuring = Measuring {
            goals: &*self.goals,
            places: &*self.places,
            user,
        };
        let named = [details.places.from(), details.places.to()];
        let (today, places) = both(
            measuring.today(&*self.person, now),
            self.places.of(user, &named),
        )
        .await;
        let (today, places) = (today?, places?);
        let attempt = Attempt {
            id: ids,
            // Before the date is cut to the clock, which is another at the next try.
            sent: content::of_move(goal, ids, &details),
            // For the store to refuse with, once it knows that no earlier try recorded it.
            judged: move_may_be_new(ids, now).and_then(|()| judge(details, &places, now)),
        };
        let made = self.goals.move_money(user, goal, attempt, now).await?;
        measuring.made(made, today).await
    }
}

/// The move with the instant its date is recorded as, once both its places may take it.
fn judge(
    mut details: MoveDetails,
    places: &[Place],
    now: OffsetDateTime,
) -> Result<NewMove, GoalsError> {
    details.occurred_at =
        recorded_at(details.occurred_at, now).map_err(|_| GoalsError::ContributionDateNotValid)?;
    let from = among(places, details.places.from())?;
    from.may_give()?;
    let to = among(places, details.places.to())?;
    to.may_receive()?;
    Ok(NewMove {
        from_currency: from.currency,
        to_currency: to.currency,
        details,
    })
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;
    use time::Duration;

    use super::*;
    use crate::application::tests::{
        add, adding, assert_code, assert_unavailable, contributions_of, goal_of, made, moving,
        place, place_in,
    };
    use crate::domain::amount::tests::{amount, figure};
    use crate::domain::goal::GoalState;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn money_goes_to_another_place_once_even_of_an_achieved_goal() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let (bank, dollars) = (place(&fakes, user), place_in(&fakes, user, Currency::USD));
        add(&fakes, user, id, bank, "100").await;
        let mut input = moving(&fakes, user, id, (bank, dollars), "40");
        input.details.to_amount = Some(amount("0.01"));

        let mover = fakes.move_money();
        let first = mover.execute(input.clone()).await.unwrap();
        assert!(matches!(&first, Made::First(_)));
        let first = first.into_record();
        assert_eq!(first.goal.state(), GoalState::Achieved);
        assert_eq!(first.progress.saved, figure("100"));
        let held = first.held_in.iter();
        let held: Vec<_> = held.map(|held| (held.held.place, held.currency)).collect();
        assert_eq!(held, [(bank, Currency::COP), (dollars, Currency::USD)]);

        // Neither place matters to a repeat, nor what became of the goal.
        fakes
            .places
            .change(dollars, |place| place.is_archived = true);
        fakes.close_goal().execute(user, id).await.unwrap();
        fakes.clock.advance(Duration::days(100));
        let repeat = mover.execute(input).await.unwrap();
        assert!(matches!(&repeat, Made::Repeat(_)));
        assert_eq!(repeat.into_record(), goal_of(&fakes, user, id).await);
        assert_eq!(contributions_of(&fakes, user, id).await.len(), 3);
    }

    #[tokio::test]
    async fn both_ids_are_new_or_both_are_the_same_move_s() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let places = (place(&fakes, user), place(&fakes, user));
        let added = adding(&fakes, user, id, places.0, "50");
        let record = fakes.record_contribution();
        record.execute(added.clone()).await.unwrap();
        let mover = fakes.move_money();
        let input = moving(&fakes, user, id, places, "10");
        mover.execute(input.clone()).await.unwrap();

        let fresh = moving(&fakes, user, id, places, "10").ids;
        let (from, to) = (input.ids.from(), input.ids.to());
        for (from, to) in [
            (from, fresh.to()),
            (fresh.from(), to),
            (to, from),
            (added.id, fresh.to()),
        ] {
            let mixed = MoveMoneyInput {
                ids: MoveIds::new(from, to).unwrap(),
                ..input.clone()
            };
            assert_code(mover.execute(mixed).await, "RECORD_ID_TAKEN");
        }
        // Nor does a contribution take the id of half of a move.
        let half = crate::application::RecordContributionInput { id: from, ..added };
        assert_code(record.execute(half).await, "RECORD_ID_TAKEN");
    }

    #[tokio::test]
    async fn what_may_not_move_is_refused_and_moves_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let [bank, archived, card] = [(); 3].map(|()| place(&fakes, user));
        add(&fakes, user, id, bank, "50").await;
        add(&fakes, user, id, archived, "10").await;
        fakes
            .places
            .change(archived, |place| place.is_archived = true);
        fakes.places.change(card, |place| place.takes_goals = false);
        let theirs = place(&fakes, UserId::generate());
        let mover = fakes.move_money();
        for (places, money, code) in [
            ((bank, archived), "1", "GOAL_PLACE_NOT_FOUND"),
            ((bank, theirs), "1", "GOAL_PLACE_NOT_FOUND"),
            ((theirs, bank), "1", "GOAL_PLACE_NOT_FOUND"),
            ((bank, card), "1", "GOAL_PLACE_NOT_ALLOWED"),
            ((card, bank), "1", "GOAL_PLACE_NOT_ALLOWED"),
            ((bank, place(&fakes, user)), "50.01", "GOAL_MONEY_NOT_THERE"),
        ] {
            let input = moving(&fakes, user, id, places, money);
            assert_code(mover.execute(input).await, code);
        }
        let mut late = moving(&fakes, user, id, (archived, bank), "10");
        let now = late.details.occurred_at;
        late.details.occurred_at = now + Duration::days(1);
        assert_code(
            mover.execute(late.clone()).await,
            "CONTRIBUTION_DATE_NOT_VALID",
        );
        assert_eq!(contributions_of(&fakes, user, id).await.len(), 2);

        // Out of an archived place it goes.
        late.details.occurred_at = now;
        let moved = mover.execute(late).await.unwrap().into_record();
        assert_eq!(moved.held_in.len(), 1);
    }

    #[tokio::test]
    async fn an_old_id_is_refused_and_an_outage_moves_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let places = (place(&fakes, user), place(&fakes, user));
        add(&fakes, user, id, places.0, "50").await;
        let input = moving(&fakes, user, id, places, "10");
        let mover = fakes.move_money();
        for outage in [
            &fakes.places.outage,
            &fakes.person.outage,
            &fakes.goals.outage,
        ] {
            outage.set(true);
            assert_unavailable(mover.execute(input.clone()).await);
            outage.set(false);
        }
        fakes.clock.advance(Duration::days(91));
        let new = moving(&fakes, user, id, places, "10").ids;
        let mixed = MoveMoneyInput {
            ids: MoveIds::new(new.from(), input.ids.to()).unwrap(),
            ..input
        };
        assert_code(mover.execute(mixed).await, "VALIDATION_FAILED");
        assert_eq!(contributions_of(&fakes, user, id).await.len(), 1);
    }
}
