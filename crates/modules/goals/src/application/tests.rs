//! What the tests of the use cases share.

use barras_kernel::{AppError, Clock, Currency, PageLimit, UserId, uuid_at};

use crate::application::{CreateGoalInput, MoveMoneyInput, RecordContributionInput};
use crate::domain::amount::tests::amount;
use crate::domain::contribution::{
    Contribution, ContributionDetails, ContributionId, ContributionKind, MoveDetails, MoveIds,
    MovePlaces,
};
use crate::domain::errors::GoalsError;
use crate::domain::goal::GoalId;
use crate::domain::goal::tests::new_goal;
use crate::domain::measured::MeasuredGoal;
use crate::domain::place::PlaceId;
use crate::domain::place::tests::place as new_place;
use crate::ports::GoalStore;
use crate::testing::Fakes;

/// The id of a goal the app makes now, by the fakes' clock.
pub(crate) fn goal_id(fakes: &Fakes) -> GoalId {
    GoalId::from_uuid(uuid_at(fakes.clock.now()))
}

fn contribution_id(fakes: &Fakes) -> ContributionId {
    ContributionId::from_uuid(uuid_at(fakes.clock.now()))
}

/// Makes a goal in pesos, with no date.
pub(crate) async fn made(fakes: &Fakes, user: UserId, target: &str) -> GoalId {
    let id = goal_id(fakes);
    let goal = new_goal(target);
    let input = CreateGoalInput { user, id, goal };
    fakes.create_goal().execute(input).await.unwrap();
    id
}

/// An account of the person's in pesos that holds 100.
pub(crate) fn place(fakes: &Fakes, user: UserId) -> PlaceId {
    place_in(fakes, user, Currency::COP)
}

pub(crate) fn place_in(fakes: &Fakes, user: UserId, currency: Currency) -> PlaceId {
    let place = new_place(currency, "100");
    let id = place.id;
    fakes.places.add(user, place);
    id
}

/// An add of money in the goal's currency, dated now, under a new id.
pub(crate) fn adding(
    fakes: &Fakes,
    user: UserId,
    goal: GoalId,
    place: PlaceId,
    money: &str,
) -> RecordContributionInput {
    RecordContributionInput {
        user,
        goal,
        id: contribution_id(fakes),
        contribution: ContributionDetails {
            kind: ContributionKind::Add,
            amount: amount(money),
            place,
            place_amount: None,
            occurred_at: fakes.clock.now(),
        },
    }
}

pub(crate) async fn add(
    fakes: &Fakes,
    user: UserId,
    goal: GoalId,
    place: PlaceId,
    money: &str,
) -> MeasuredGoal {
    let input = adding(fakes, user, goal, place, money);
    let made = fakes.record_contribution().execute(input).await;
    made.unwrap().into_record()
}

/// A move of money from the first place to the second, dated now, under two new ids.
pub(crate) fn moving(
    fakes: &Fakes,
    user: UserId,
    goal: GoalId,
    (from, to): (PlaceId, PlaceId),
    money: &str,
) -> MoveMoneyInput {
    let new = || contribution_id(fakes);
    MoveMoneyInput {
        user,
        goal,
        ids: MoveIds::new(new(), new()).unwrap(),
        details: MoveDetails {
            places: MovePlaces::new(from, to).unwrap(),
            amount: amount(money),
            from_amount: None,
            to_amount: None,
            occurred_at: fakes.clock.now(),
        },
    }
}

pub(crate) async fn goal_of(fakes: &Fakes, user: UserId, id: GoalId) -> MeasuredGoal {
    fakes.get_goal().execute(user, id).await.unwrap()
}

pub(crate) async fn contributions_of(
    fakes: &Fakes,
    user: UserId,
    goal: GoalId,
) -> Vec<Contribution> {
    let page = fakes
        .goals
        .contributions(user, goal, PageLimit::LARGEST, None);
    page.await.unwrap().items
}

#[track_caller]
pub(crate) fn assert_code<T>(result: Result<T, GoalsError>, code: &str) {
    assert_eq!(result.err().map(|error| error.code()), Some(code));
}

#[track_caller]
pub(crate) fn assert_unavailable<T>(result: Result<T, GoalsError>) {
    assert_code(result, "GOALS_UNAVAILABLE");
}
