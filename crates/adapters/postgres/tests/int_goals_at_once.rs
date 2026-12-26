//! Writes of goals that meet (BAR-50 spec §3.8, §6), against a real Postgres in a container of each
//! test's own, with the locks a test holds so that they do: two that spend one sum, two that reach one
//! target, two at the limit; one beside a close, beside the purge, beside capital's own writes of the
//! same places; both halves of a move deleted; and each sent twice at once. None waits for another
//! that waits for it: Postgres would end one of the two with an error, which no test here takes.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod goals;
mod ledger;

use std::pin::Pin;

use barras_adapter_postgres::{
    CapitalInvestmentRepository, CapitalTransferRepository, DeletionRepository, GoalRepository,
};
use barras_capital::domain::movement::{Movement, MovementFigures, MovementId};
use barras_capital::domain::movement_account::NamedAccount;
use barras_capital::domain::movement_kind::MovementKind;
use barras_capital::domain::quantity::{Quantity, UnitPrice};
use barras_capital::domain::transfer::{NewTransfer, TransferAccounts, TransferId};
use barras_capital::ports::{InvestmentStore, TransferStore};
use barras_capital::testing::{movement_attempt, transfer_attempt};
use barras_goals::domain::claim::Made;
use barras_goals::domain::contribution::{ContributionId, MoveIds, NewContribution};
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::goal::{GoalChange, GoalId, GoalState};
use barras_goals::domain::held::SavedGoal;
use barras_goals::domain::name::GoalName;
use barras_goals::domain::place::PlaceId;
use barras_goals::ports::GoalStore;
use barras_identity::ports::{Purge, PurgeStore};
use barras_kernel::UserId;
use time::macros::date;
use tokio::task::JoinHandle;

use goals::{
    Recorded, Stored, add, amount, code, contribution_attempt, goal_attempt, move_attempt,
    move_ids, new_goal, take_back, uuid_of,
};
use ledger::{Held, at, units};

type Code = Option<&'static str>;

/// A write that goes on while the test does.
fn going<T: Send + 'static>(
    stored: &Stored,
    write: impl FnOnce(GoalRepository) -> Pin<Box<dyn Future<Output = T> + Send>>,
) -> JoinHandle<T> {
    tokio::spawn(write(stored.goals.clone()))
}

fn contributing(
    stored: &Stored,
    user: UserId,
    goal: GoalId,
    id: ContributionId,
    new: NewContribution,
) -> JoinHandle<Recorded> {
    let attempt = contribution_attempt(goal, id, new);
    going(stored, move |store| {
        Box::pin(async move { store.contribute(user, goal, attempt, at(2)).await })
    })
}

fn moving(
    stored: &Stored,
    user: UserId,
    goal: GoalId,
    ids: MoveIds,
    places: (PlaceId, PlaceId),
) -> JoinHandle<Recorded> {
    let attempt = move_attempt(goal, ids, places, "10");
    going(stored, move |store| {
        Box::pin(async move { store.move_money(user, goal, attempt, at(2)).await })
    })
}

fn creating(stored: &Stored, user: UserId, id: GoalId) -> JoinHandle<Recorded> {
    let attempt = goal_attempt(id, new_goal("100"));
    going(stored, move |store| {
        Box::pin(async move { store.create(user, attempt, at(2)).await })
    })
}

fn deleting(
    stored: &Stored,
    user: UserId,
    goal: GoalId,
    id: ContributionId,
) -> JoinHandle<Result<SavedGoal, GoalsError>> {
    going(stored, move |store| {
        Box::pin(async move { store.delete_contribution(user, goal, id, at(3)).await })
    })
}

fn raising(
    stored: &Stored,
    user: UserId,
    goal: GoalId,
) -> JoinHandle<Result<SavedGoal, GoalsError>> {
    let change = GoalChange {
        name: GoalName::parse("Viaje").unwrap(),
        target: amount("1000"),
        due_on: None,
    };
    let today = date!(2027 - 01 - 15);
    going(stored, move |store| {
        Box::pin(async move { store.edit(user, goal, change, today, at(2)).await })
    })
}

fn closing(stored: &Stored, user: UserId, goal: GoalId) -> JoinHandle<Result<(), GoalsError>> {
    going(stored, move |store| {
        Box::pin(async move { store.close(user, goal, at(2)).await })
    })
}

/// Holds the row of the goal, and whatever waits for it.
async fn held_goal(stored: &Stored, goal: GoalId) -> Held {
    let statement = "SELECT FROM barras.goals WHERE id = ANY($1) FOR UPDATE";
    Held::on(&stored.ledger, statement, &[goal.as_uuid()]).await
}

/// Holds the lock that orders the person's goals.
async fn held_goals(stored: &Stored, user: UserId) -> Held {
    let statement = "SELECT pg_advisory_xact_lock(x'474F414C'::int, \
                         ('x' || right(($1)[1]::text, 8))::bit(32)::int)";
    Held::on(&stored.ledger, statement, &[user.as_uuid()]).await
}

/// The account, as a row that no session may hold: the test fails when one does.
async fn assert_free(stored: &Stored, place: PlaceId) {
    let statement = "SELECT FROM barras.accounts WHERE id = ANY($1) FOR UPDATE NOWAIT";
    let free = Held::on(&stored.ledger, statement, &[uuid_of(place)]).await;
    free.release().await;
}

/// Two codes in an order that does not depend on which write went first.
async fn both<A, B>(
    one: JoinHandle<Result<A, GoalsError>>,
    other: JoinHandle<Result<B, GoalsError>>,
) -> [Code; 2] {
    let mut codes = [code(&one.await.unwrap()), code(&other.await.unwrap())];
    codes.sort_unstable();
    codes
}

#[tokio::test]
async fn of_two_writes_that_need_the_same_money_one_is_kept() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let (place, wallet) = (stored.account(user).await, stored.account(user).await);
    let goal = stored.goal(user, "100").await;
    stored.add(user, goal, place, "10").await;
    for (round, left) in [(0, "4.00"), (1, "10.00")] {
        let held = held_goal(&stored, goal).await;
        let new = ContributionId::generate;
        let one = contributing(&stored, user, goal, new(), take_back(place, "6"));
        let other = if round == 0 {
            contributing(&stored, user, goal, new(), take_back(place, "6"))
        } else {
            moving(&stored, user, goal, move_ids(), (place, wallet))
        };
        stored.ledger.waiting_for_a_lock(2).await;
        held.release().await;
        let codes = both(one, other).await;
        assert_eq!(codes, [None, Some("GOAL_MONEY_NOT_THERE")]);
        let saved = stored.saved(user, goal).await;
        // Of the second round, either the six went or the ten moved.
        assert!(saved == left || (round == 1 && saved == "4.00"), "{saved}");
        stored.add(user, goal, place, "6").await;
    }
}

#[tokio::test]
async fn two_contributions_that_each_reach_the_target_achieve_it_once() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let place = stored.account(user).await;
    let goal = stored.goal(user, "100").await;
    stored.add(user, goal, place, "60").await;
    let held = held_goal(&stored, goal).await;
    let new = ContributionId::generate;
    let one = contributing(&stored, user, goal, new(), add(place, "40"));
    let other = contributing(&stored, user, goal, new(), add(place, "50"));
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    assert_eq!(both(one, other).await, [None, Some("GOAL_ACHIEVED")]);
    let saved = stored.goals.find(user, goal).await.unwrap();
    assert_eq!(saved.goal.state(), GoalState::Achieved);
    assert!(!saved.goal.achieved.unwrap().by_hand);
    let total = stored.saved(user, goal).await;
    assert!(["100.00", "110.00"].contains(&total.as_str()), "{total}");
}

#[tokio::test]
async fn a_contribution_beside_a_close_is_kept_before_it_or_refused_after() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let place = stored.account(user).await;
    for is_close_first in [true, false] {
        let goal = stored.goal(user, "100").await;
        let id = ContributionId::generate();
        let held = held_goal(&stored, goal).await;
        let (close, contribute);
        if is_close_first {
            close = closing(&stored, user, goal);
            stored.ledger.waiting_for_a_lock(1).await;
            contribute = contributing(&stored, user, goal, id, add(place, "5"));
        } else {
            contribute = contributing(&stored, user, goal, id, add(place, "5"));
            stored.ledger.waiting_for_a_lock(1).await;
            close = closing(&stored, user, goal);
        }
        stored.ledger.waiting_for_a_lock(2).await;
        held.release().await;

        assert_eq!(code(&close.await.unwrap()), None);
        let contributed = contribute.await.unwrap();
        let (refusal, saved, claims) = if is_close_first {
            (Some("GOAL_CLOSED"), "0.00", "0 0")
        } else {
            (None, "5.00", "1 0")
        };
        assert_eq!(code(&contributed), refusal);
        assert_eq!(stored.saved(user, goal).await, saved);
        assert_eq!(stored.claims(&[id.as_uuid()]).await, claims);
        let after = stored.goals.find(user, goal).await.unwrap();
        assert_eq!(after.goal.state(), GoalState::Closed);
    }
}

#[tokio::test]
async fn every_write_waits_for_the_purge_with_nothing_it_reaches_and_finds_no_one() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let (place, wallet) = (stored.account(user).await, stored.account(user).await);
    let goal = stored.goal(user, "100").await;
    let kept = stored.add(user, goal, place, "50").await;
    let purge = Held::person(&stored.ledger, user).await;
    let id = ContributionId::generate();
    let create = creating(&stored, user, GoalId::generate());
    let contribute = contributing(&stored, user, goal, id, add(place, "5"));
    let relocate = moving(&stored, user, goal, move_ids(), (place, wallet));
    let edit = raising(&stored, user, goal);
    let close = closing(&stored, user, goal);
    let delete = deleting(&stored, user, goal, kept);
    stored.ledger.waiting_for_a_lock(6).await;
    let tables = ["goals", "goal_contributions", "record_claims", "accounts"];
    purge.purge(user, &tables).await;

    // As a create of capital's, which has no person to belong to either.
    assert_eq!(code(&create.await.unwrap()), Some("GOALS_UNAVAILABLE"));
    let none = Some("GOAL_NOT_FOUND");
    assert_eq!(code(&contribute.await.unwrap()), none);
    assert_eq!(code(&relocate.await.unwrap()), none);
    assert_eq!(code(&edit.await.unwrap()), none);
    assert_eq!(code(&close.await.unwrap()), none);
    assert_eq!(code(&delete.await.unwrap()), none);
    let left = "SELECT concat_ws(' ', cardinality($1), \
                    (SELECT count(*) FROM barras.goals), \
                    (SELECT count(*) FROM barras.goal_contributions), \
                    (SELECT count(*) FROM barras.record_claims))";
    assert_eq!(stored.text(left, &[user.as_uuid()]).await, "1 0 0 0");
}

#[tokio::test]
async fn the_purge_passes_over_a_person_whose_contribution_is_being_written() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let place = stored.account(user).await;
    let goal = stored.goal(user, "100").await;
    let held = held_goal(&stored, goal).await;
    let id = ContributionId::generate();
    let contribute = contributing(&stored, user, goal, id, add(place, "5"));
    stored.ledger.waiting_for_a_lock(1).await;

    let deletions = DeletionRepository::new(&stored.ledger.pools);
    let purge = deletions.purge(user, at(9)).await.unwrap();
    assert!(matches!(purge, Purge::Passed), "{purge:?}");
    held.release().await;
    assert_eq!(code(&contribute.await.unwrap()), None);
    assert_eq!(stored.saved(user, goal).await, "5.00");
}

#[tokio::test]
async fn a_move_beside_a_transfer_between_the_same_accounts_waits_for_the_first_with_neither() {
    let stored = Stored::start().await;
    let transfers = CapitalTransferRepository::new(&stored.ledger.pools);
    let user = stored.ledger.user().await;
    let (one, two) = (stored.account(user).await, stored.account(user).await);
    let (first, second) = if one < two { (one, two) } else { (two, one) };
    for (from, to) in [(first, second), (second, first)] {
        let goal = stored.goal(user, "100").await;
        stored.add(user, goal, from, "10").await;
        let held = Held::on(
            &stored.ledger,
            "SELECT FROM barras.accounts WHERE id = ANY($1) FOR UPDATE",
            &[uuid_of(first)],
        )
        .await;
        let relocate = moving(&stored, user, goal, move_ids(), (from, to));
        stored.ledger.waiting_for_a_lock(1).await;
        // The transfer goes the other way.
        let account = |place| barras_capital::domain::account::AccountId::from_uuid(uuid_of(place));
        let new = NewTransfer {
            accounts: TransferAccounts::new(account(to), account(from)).unwrap(),
            sent: barras_capital::domain::amount::Amount::new(units(5)).unwrap(),
            received: None,
            occurred_at: at(0),
            note: None,
        };
        let attempt = transfer_attempt(TransferId::generate(), new);
        let store = transfers.clone();
        let transfer = tokio::spawn(async move { store.record(user, attempt, at(2)).await });
        stored.ledger.waiting_for_a_lock(2).await;
        assert_free(&stored, second).await;
        held.release().await;

        assert_eq!(code(&relocate.await.unwrap()), None);
        assert!(transfer.await.unwrap().is_ok());
        let after = stored.goals.find(user, goal).await.unwrap();
        assert_eq!(after.held.len(), 1);
        assert_eq!(after.held[0].place, to);
    }
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_move_beside_a_buy_waits_for_the_investment_before_it_holds_the_account() {
    let stored = Stored::start().await;
    let investments = CapitalInvestmentRepository::new(&stored.ledger.pools);
    let user = stored.ledger.user().await;
    let (account, coins) = (stored.account(user).await, stored.investment(user).await);
    let goal = stored.goal(user, "100").await;
    stored.add(user, goal, account, "10").await;
    let held = Held::on(
        &stored.ledger,
        "SELECT FROM barras.investments WHERE id = ANY($1) FOR UPDATE",
        &[uuid_of(coins)],
    )
    .await;
    let relocate = moving(&stored, user, goal, move_ids(), (account, coins));
    stored.ledger.waiting_for_a_lock(1).await;
    let figures = MovementFigures::Trade {
        quantity: Quantity::new(units(1)).unwrap(),
        unit_price: UnitPrice::new(units(7)).unwrap(),
    };
    let buy = Movement::new(MovementId::generate(), MovementKind::Buy, at(0), figures).unwrap();
    let named = Some(NamedAccount {
        id: barras_capital::domain::account::AccountId::from_uuid(uuid_of(account)),
        amount: Some(barras_capital::domain::amount::Amount::new(units(9)).unwrap()),
    });
    let investment = barras_capital::domain::investment::InvestmentId::from_uuid(uuid_of(coins));
    let attempt = movement_attempt(investment, buy, named);
    let buying = tokio::spawn(async move {
        let store = investments;
        store.record(user, investment, attempt, named, at(2)).await
    });
    stored.ledger.waiting_for_a_lock(2).await;
    assert_free(&stored, account).await;
    held.release().await;

    assert_eq!(code(&relocate.await.unwrap()), None);
    assert!(buying.await.unwrap().is_ok());
    let after = stored.goals.find(user, goal).await.unwrap();
    assert_eq!((after.held.len(), after.held[0].place), (1, coins));
    stored.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn both_halves_of_a_move_deleted_at_once_are_one_deletion() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let (place, wallet) = (stored.account(user).await, stored.account(user).await);
    let goal = stored.goal(user, "100").await;
    stored.add(user, goal, place, "10").await;
    for is_first_half_first in [true, false] {
        let ids = move_ids();
        let moved = moving(&stored, user, goal, ids, (place, wallet)).await;
        assert_eq!(code(&moved.unwrap()), None);
        let (one, other) = if is_first_half_first {
            (ids.from(), ids.to())
        } else {
            (ids.to(), ids.from())
        };
        let held = held_goal(&stored, goal).await;
        let one = deleting(&stored, user, goal, one);
        stored.ledger.waiting_for_a_lock(1).await;
        let other = deleting(&stored, user, goal, other);
        stored.ledger.waiting_for_a_lock(2).await;
        held.release().await;

        assert_eq!(code(&one.await.unwrap()), None);
        let refused = code(&other.await.unwrap());
        assert_eq!(refused, Some("CONTRIBUTION_NOT_FOUND"));
        let after = stored.goals.find(user, goal).await.unwrap();
        assert_eq!((after.held.len(), after.held[0].place), (1, place));
        let ids = [ids.from().as_uuid(), ids.to().as_uuid()];
        assert_eq!(stored.claims(&ids).await, "0 2");
    }
}

/// Gives the person `count` active goals.
async fn fill(stored: &Stored, user: UserId, count: usize) {
    let fill = format!(
        "INSERT INTO barras.goals \
             (id, user_id, name, target, currency, achieved_by_hand, created_at, updated_at) \
         SELECT uuidv7(), ($1)[1], 'Meta', 1, 'COP', false, now(), now() \
         FROM generate_series(1, {count})"
    );
    stored.ledger.run(&fill, &[user.as_uuid()]).await;
}

#[tokio::test]
async fn of_the_writes_that_would_each_leave_a_fiftieth_active_goal_one_is_kept() {
    let stored = Stored::start().await;
    let limit = Some("GOAL_LIMIT_REACHED");
    for round in 0..3 {
        let user = stored.ledger.user().await;
        let place = stored.account(user).await;
        let achieved = stored.goal(user, "10").await;
        let reaches = stored.add(user, achieved, place, "10").await;
        fill(&stored, user, 49).await;
        let held = held_goals(&stored, user).await;
        let create = creating(&stored, user, GoalId::generate());
        let codes = match round {
            0 => {
                let other = creating(&stored, user, GoalId::generate());
                stored.ledger.waiting_for_a_lock(2).await;
                held.release().await;
                both(create, other).await
            }
            1 => {
                let other = raising(&stored, user, achieved);
                stored.ledger.waiting_for_a_lock(2).await;
                held.release().await;
                both(create, other).await
            }
            _ => {
                let other = deleting(&stored, user, achieved, reaches);
                stored.ledger.waiting_for_a_lock(2).await;
                held.release().await;
                both(create, other).await
            }
        };
        assert_eq!(codes, [None, limit], "round {round}");
        let active = stored.goals.active(user).await.unwrap();
        assert_eq!(active[0].count, 50, "round {round}");
    }
}

/// The first try makes the record, and the second repeats it with the same goal.
async fn assert_once(first: JoinHandle<Recorded>, second: JoinHandle<Recorded>) {
    let (first, second) = (
        first.await.unwrap().unwrap(),
        second.await.unwrap().unwrap(),
    );
    assert!(matches!(first, Made::First(_)));
    assert!(matches!(second, Made::Repeat(_)));
    let (first, second) = (first.into_record(), second.into_record());
    assert_eq!(first.goal, second.goal);
    assert_eq!(first.saved(), second.saved());
}

#[tokio::test]
async fn two_tries_at_once_make_a_goal_a_contribution_and_a_move_once() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let (place, wallet) = (stored.account(user).await, stored.account(user).await);

    let goal = GoalId::generate();
    let held = held_goals(&stored, user).await;
    let first = creating(&stored, user, goal);
    stored.ledger.waiting_for_a_lock(1).await;
    let second = creating(&stored, user, goal);
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;
    assert_once(first, second).await;

    // The one that achieves the goal, whose repeat no achieved goal refuses.
    let id = ContributionId::generate();
    let held = held_goal(&stored, goal).await;
    let first = contributing(&stored, user, goal, id, add(place, "100"));
    stored.ledger.waiting_for_a_lock(1).await;
    let second = contributing(&stored, user, goal, id, add(place, "100"));
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;
    assert_once(first, second).await;

    let ids = move_ids();
    let held = held_goal(&stored, goal).await;
    let first = moving(&stored, user, goal, ids, (place, wallet));
    stored.ledger.waiting_for_a_lock(1).await;
    let second = moving(&stored, user, goal, ids, (place, wallet));
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;
    assert_once(first, second).await;
    assert_eq!(stored.saved(user, goal).await, "100.00");
    let count = "SELECT count(*)::text FROM barras.goal_contributions WHERE goal_id = ANY($1)";
    assert_eq!(stored.text(count, &[goal.as_uuid()]).await, "3");
}

#[tokio::test]
async fn one_id_sent_to_two_goals_at_once_is_of_the_first_and_a_repeat_that_meets_a_deletion_is_deleted()
 {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let place = stored.account(user).await;
    let (goal, other) = (
        stored.goal(user, "100").await,
        stored.goal(user, "100").await,
    );
    let id = ContributionId::generate();
    let held = held_goal(&stored, goal).await;
    let first = contributing(&stored, user, goal, id, add(place, "5"));
    stored.ledger.waiting_for_a_lock(1).await;
    let second = contributing(&stored, user, other, id, add(place, "5"));
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;
    assert_eq!(code(&first.await.unwrap()), None);
    assert_eq!(code(&second.await.unwrap()), Some("RECORD_ID_TAKEN"));
    assert_eq!(stored.saved(user, other).await, "0.00");

    let held = held_goal(&stored, goal).await;
    let delete = deleting(&stored, user, goal, id);
    stored.ledger.waiting_for_a_lock(1).await;
    let repeat = contributing(&stored, user, goal, id, add(place, "5"));
    stored.ledger.waiting_for_a_lock(2).await;
    held.release().await;
    assert_eq!(code(&delete.await.unwrap()), None);
    assert_eq!(code(&repeat.await.unwrap()), Some("RECORD_DELETED"));
    assert_eq!(stored.saved(user, goal).await, "0.00");
}

// No lock of the test's own here: the writes meet as they fall, over the same two accounts, the same
// two goals and ids that cross.
#[tokio::test]
async fn many_writes_that_cross_end_and_none_waits_for_ever() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let (one, two) = (stored.account(user).await, stored.account(user).await);
    let goals = [
        stored.goal(user, "10000").await,
        stored.goal(user, "10000").await,
    ];
    for goal in goals {
        stored.add(user, goal, one, "500").await;
        stored.add(user, goal, two, "500").await;
    }
    for _ in 0..10 {
        let ids = move_ids();
        let crossed = MoveIds::new(ids.to(), ids.from()).unwrap();
        let moves = [
            moving(&stored, user, goals[0], ids, (one, two)),
            moving(&stored, user, goals[1], crossed, (two, one)),
            moving(&stored, user, goals[0], move_ids(), (two, one)),
            moving(&stored, user, goals[1], move_ids(), (one, two)),
        ];
        let mut codes = vec![];
        for made in moves {
            codes.push(code(&made.await.unwrap()));
        }
        // One id goes to one goal; which one, chance says.
        codes[..2].sort_unstable();
        assert_eq!(codes, [None, Some("RECORD_ID_TAKEN"), None, None]);
        let deletions = [
            deleting(&stored, user, goals[0], ids.from()),
            deleting(&stored, user, goals[0], ids.to()),
            deleting(&stored, user, goals[1], ids.to()),
            deleting(&stored, user, goals[1], ids.from()),
        ];
        let mut deleted = 0;
        for deletion in deletions {
            match code(&deletion.await.unwrap()) {
                None => deleted += 1,
                refusal => assert_eq!(refusal, Some("CONTRIBUTION_NOT_FOUND")),
            }
        }
        assert_eq!(deleted, 1);
    }
    for goal in goals {
        assert_eq!(stored.saved(user, goal).await, "1000.00");
    }
}
