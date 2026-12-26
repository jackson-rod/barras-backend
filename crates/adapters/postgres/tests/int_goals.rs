//! A person's goals and the money set aside for them, against a real Postgres in a container of each
//! test's own: the store answers a whole life as the module's fake does, and moves no balance;
//! another person's goal, account and investment; the limits; the bounds of the clock and of an
//! amount; what the tables themselves refuse; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod goals;
mod ledger;

use std::num::NonZeroU32;

use barras_adapter_postgres::{DatabaseUrl, GoalRepository, Pools};
use barras_goals::domain::claim::Made;
use barras_goals::domain::contribution::{Contribution, ContributionId, ContributionKey, MoveIds};
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::goal::{GoalChange, GoalId, GoalKey, GoalState, NewGoal};
use barras_goals::domain::held::SavedGoal;
use barras_goals::domain::name::GoalName;
use barras_goals::domain::place::{AccountId, InvestmentId, PlaceId, SetAside};
use barras_goals::domain::summary::ActiveGoals;
use barras_goals::ports::GoalStore;
use barras_goals::testing::FakeGoalStore;
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{Currency, PageLimit, TimeZone, UserId};
use barras_testkit::closed_port;
use time::macros::{date, datetime};
use time::{Date, Duration, OffsetDateTime};

use goals::{
    Recorded, Stored, add, amount, code, contribution_attempt, goal_attempt, in_dollars,
    move_attempt, move_ids, new_goal, refused, take_back, uuid_of,
};
use ledger::at;

const TODAY: Date = date!(2027 - 01 - 15);

/// What a store answered, in a form that two stores answer alike.
#[derive(Debug, PartialEq)]
enum Answer {
    Refused(&'static str),
    Goal(SavedGoal),
    Repeat(SavedGoal),
    Closed,
    Goals(Vec<SavedGoal>),
    Contributions(Vec<Contribution>),
    Active(Vec<ActiveGoals>),
    SetAside(Vec<SetAside>),
}

/// The goal with its places in an order of their own, since `held` is in none.
fn sorted(mut saved: SavedGoal) -> SavedGoal {
    saved.held.sort_by_key(|held| held.place);
    saved
}

fn told<T>(answer: Result<T, GoalsError>, tell: impl FnOnce(T) -> Answer) -> Answer {
    let refusal = code(&answer);
    answer.map_or_else(|_| Answer::Refused(refusal.unwrap()), tell)
}

fn goal(answer: Result<SavedGoal, GoalsError>) -> Answer {
    told(answer, |saved| Answer::Goal(sorted(saved)))
}

fn made(answer: Recorded) -> Answer {
    told(answer, |made| match made {
        Made::First(saved) => Answer::Goal(sorted(saved)),
        Made::Repeat(saved) => Answer::Repeat(sorted(saved)),
    })
}

/// One person's store, and the answers it gave so far.
struct Told<'a> {
    store: &'a dyn GoalStore,
    user: UserId,
    answers: Vec<Answer>,
}

impl Told<'_> {
    async fn create(&mut self, id: GoalId, new: NewGoal, minute: i64) {
        let attempt = goal_attempt(id, new);
        let answer = self.store.create(self.user, attempt, at(minute)).await;
        self.answers.push(made(answer));
    }

    async fn contribute(
        &mut self,
        goal: GoalId,
        id: ContributionId,
        new: barras_goals::domain::contribution::NewContribution,
        minute: i64,
    ) {
        let attempt = contribution_attempt(goal, id, new);
        let answer = self.store.contribute(self.user, goal, attempt, at(minute));
        self.answers.push(made(answer.await));
    }

    async fn relocate(
        &mut self,
        goal: GoalId,
        ids: MoveIds,
        places: (PlaceId, PlaceId),
        money: &str,
    ) {
        let attempt = move_attempt(goal, ids, places, money);
        let answer = self.store.move_money(self.user, goal, attempt, at(5)).await;
        self.answers.push(made(answer));
    }

    async fn edit(&mut self, id: GoalId, target: &str, due_on: Option<Date>, minute: i64) {
        let change = GoalChange {
            name: GoalName::parse("Viaje a Leticia").unwrap(),
            target: amount(target),
            due_on,
        };
        let answer = self.store.edit(self.user, id, change, TODAY, at(minute));
        self.answers.push(goal(answer.await));
    }

    async fn achieve(&mut self, id: GoalId, minute: i64) {
        let answer = self.store.achieve(self.user, id, at(minute)).await;
        self.answers.push(goal(answer));
    }

    async fn close(&mut self, id: GoalId, minute: i64) {
        let answer = self.store.close(self.user, id, at(minute)).await;
        self.answers.push(told(answer, |()| Answer::Closed));
    }

    async fn delete(&mut self, goal_id: GoalId, id: ContributionId, minute: i64) {
        let answer = self
            .store
            .delete_contribution(self.user, goal_id, id, at(minute));
        self.answers.push(goal(answer.await));
    }

    /// Every read there is, a page of one record at a time.
    async fn read(&mut self, goals: &[GoalId], places: &[PlaceId]) {
        let one = PageLimit::new(1).unwrap();
        for state in GoalState::ALL {
            let (mut read, mut after) = (vec![], None);
            loop {
                let page = self.store.list(self.user, *state, one, after).await;
                let page = page.unwrap();
                read.extend(page.items.into_iter().map(sorted));
                let Some(next) = page.next else { break };
                after = Some(GoalKey::decode(next.as_str()).unwrap());
            }
            self.answers.push(Answer::Goals(read));
        }
        for id in goals {
            self.answers
                .push(goal(self.store.find(self.user, *id).await));
            let (mut read, mut after) = (vec![], None);
            let refusal = loop {
                let page = self.store.contributions(self.user, *id, one, after).await;
                if let Some(refusal) = code(&page) {
                    break Some(refusal);
                }
                let page = page.unwrap();
                read.extend(page.items);
                let Some(next) = page.next else { break None };
                after = Some(ContributionKey::decode(next.as_str()).unwrap());
            };
            let read = refusal.map_or_else(|| Answer::Contributions(read), Answer::Refused);
            self.answers.push(read);
        }
        let active = self.store.active(self.user).await;
        self.answers.push(told(active, Answer::Active));
        let set_aside = self.store.set_aside(self.user, places).await;
        self.answers.push(told(set_aside, |mut set_aside| {
            set_aside.retain(|row| !row.amount.amount().is_zero());
            set_aside.sort_by_key(|row| row.place);
            Answer::SetAside(set_aside)
        }));
    }
}

/// The ids of one life, so that two stores live the same.
struct Life {
    goals: [GoalId; 4],
    contributions: Vec<ContributionId>,
    moves: Vec<MoveIds>,
    bank: PlaceId,
    wallet: PlaceId,
    coins: PlaceId,
}

/// What each store answers to a life of every write and of each refusal of a store's.
async fn live(store: &dyn GoalStore, user: UserId, life: &Life) -> Vec<Answer> {
    let mut told = Told {
        store,
        user,
        answers: vec![],
    };
    let [trip, dollars, late, never] = life.goals;
    let ids = &life.contributions;
    let Life {
        bank,
        wallet,
        coins,
        ..
    } = *life;
    let places = [bank, wallet, coins];

    told.create(trip, new_goal("100"), 0).await;
    told.create(trip, new_goal("100"), 1).await;
    told.create(trip, new_goal("101"), 1).await;
    let in_other = NewGoal {
        currency: Currency::USD,
        due_on: Some(date!(2027 - 06 - 30)),
        ..new_goal("7.05")
    };
    // At one instant, so that the id alone orders them.
    told.create(dollars, in_other, 1).await;
    told.create(late, new_goal("50"), 1).await;
    told.read(&life.goals, &places).await;

    // Set aside from two places, sent again, and taken back.
    told.contribute(trip, ids[0], add(bank, "40.10"), 2).await;
    told.contribute(trip, ids[0], add(bank, "40.10"), 3).await;
    told.contribute(trip, ids[0], add(bank, "40"), 3).await;
    told.contribute(late, ids[0], add(bank, "40.10"), 3).await;
    let coin = |new| in_dollars(new, "3");
    told.contribute(trip, ids[1], coin(add(coins, "30")), 3)
        .await;
    told.contribute(late, ids[2], add(bank, "49.99"), 3).await;
    told.contribute(trip, ids[3], take_back(bank, "40.11"), 3)
        .await;
    told.contribute(trip, ids[3], take_back(bank, "0.10"), 3)
        .await;
    let (mut unsaid, mut said) = (coin(add(coins, "1")), coin(add(bank, "1")));
    unsaid.details.place_amount = None;
    said.place_currency = Currency::COP;
    told.contribute(trip, ids[4], unsaid, 3).await;
    told.contribute(trip, ids[4], said, 3).await;
    told.contribute(never, ids[4], add(bank, "1"), 3).await;
    told.read(&life.goals, &places).await;

    // Moved, and moved again under the same ids, under one of them and under one used before.
    let [away, back, mixed, used] = life.moves[..] else {
        unreachable!("four moves")
    };
    told.relocate(trip, away, (bank, wallet), "15").await;
    told.relocate(trip, away, (bank, wallet), "15").await;
    told.relocate(trip, mixed, (bank, wallet), "15").await;
    told.relocate(trip, used, (bank, wallet), "1").await;
    told.relocate(trip, back, (coins, wallet), "30").await;
    told.relocate(trip, mixed, (wallet, coins), "46").await;
    told.read(&life.goals, &places).await;
    told.delete(trip, away.to(), 6).await;
    told.delete(trip, away.from(), 6).await;
    told.relocate(trip, away, (bank, wallet), "15").await;
    told.read(&life.goals, &places).await;

    // Reached, by a contribution whose repeat is no refusal, and active again without it.
    told.contribute(trip, ids[5], add(wallet, "30"), 7).await;
    told.contribute(trip, ids[5], add(wallet, "30"), 8).await;
    told.contribute(trip, ids[6], add(wallet, "1"), 8).await;
    told.read(&life.goals, &places).await;
    told.delete(trip, ids[5], 9).await;
    told.delete(trip, ids[5], 9).await;
    told.contribute(trip, ids[5], add(wallet, "30"), 9).await;
    told.delete(late, ids[0], 9).await;
    told.delete(never, ids[0], 9).await;

    // Edited down to what is saved, and up again; achieved by hand; closed twice.
    told.edit(trip, "70", Some(TODAY), 10).await;
    told.edit(trip, "70", Some(date!(2027 - 01 - 16)), 10).await;
    told.edit(trip, "70.01", None, 11).await;
    told.edit(never, "70", None, 11).await;
    told.achieve(late, 12).await;
    told.achieve(late, 13).await;
    told.achieve(never, 13).await;
    told.read(&life.goals, &places).await;
    told.close(dollars, 14).await;
    told.close(late, 14).await;
    told.close(late, 15).await;
    told.close(never, 15).await;
    told.contribute(late, ids[2], add(bank, "49.99"), 16).await;
    told.contribute(late, ids[6], add(bank, "1"), 16).await;
    told.delete(late, ids[2], 16).await;
    told.edit(late, "1", None, 16).await;
    told.read(&life.goals, &places).await;
    told.answers
}

/// All that capital keeps of everyone, as text.
const CAPITAL: &str = "SELECT concat_ws(' | ', $1::uuid[], \
    (SELECT json_agg(a ORDER BY id)::text FROM barras.accounts a), \
    (SELECT json_agg(i ORDER BY id)::text FROM barras.investments i), \
    (SELECT json_agg(t)::text FROM barras.transactions t), \
    (SELECT json_agg(t)::text FROM barras.transfers t), \
    (SELECT json_agg(m)::text FROM barras.investment_movements m))";

#[tokio::test]
async fn a_whole_life_is_answered_as_the_fake_answers_it_and_moves_no_balance() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let mut contributions: Vec<ContributionId> =
        (0..7).map(|_| ContributionId::generate()).collect();
    contributions.sort_unstable_by_key(|id| id.as_uuid());
    let (away, back) = (move_ids(), move_ids());
    let life = Life {
        goals: std::array::from_fn(|_| GoalId::generate()),
        moves: vec![
            away,
            back,
            MoveIds::new(away.from(), ContributionId::generate()).unwrap(),
            MoveIds::new(ContributionId::generate(), contributions[0]).unwrap(),
        ],
        contributions,
        bank: stored.account(user).await,
        wallet: stored.account(user).await,
        coins: stored.investment(user).await,
    };
    let capital = stored.text(CAPITAL, &[]).await;
    let fake = FakeGoalStore::default();

    let answered = live(&stored.goals, user, &life).await;
    let expected = live(&fake, user, &life).await;

    for (step, (answered, expected)) in answered.iter().zip(&expected).enumerate() {
        assert_eq!(answered, expected, "step {step}");
    }
    assert_eq!(answered.len(), expected.len());
    // The life meets every refusal of a store's but those of the limits and of the ranges.
    for refusal in [
        "GOAL_NOT_FOUND",
        "GOAL_CLOSED",
        "GOAL_ACHIEVED",
        "GOAL_DATE_NOT_VALID",
        "CONTRIBUTION_NOT_FOUND",
        "GOAL_MONEY_NOT_THERE",
        "CONVERTED_AMOUNT_NOT_VALID",
        "RECORD_ID_TAKEN",
        "RECORD_DELETED",
    ] {
        assert!(answered.contains(&Answer::Refused(refusal)), "{refusal}");
    }
    assert_eq!(stored.text(CAPITAL, &[]).await, capital);
}

#[tokio::test]
async fn a_repeat_answers_the_goal_as_it_is_now_whatever_its_use_case_has_against_it() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let place = stored.account(user).await;
    let goal = stored.goal(user, "100").await;
    let id = ContributionId::generate();
    let attempt = || contribution_attempt(goal, id, add(place, "5"));

    let first = stored
        .goals
        .contribute(user, goal, refused(attempt()), at(1));
    assert_eq!(code(&first.await), Some("CONTRIBUTION_DATE_NOT_VALID"));
    assert_eq!(stored.claims(&[id.as_uuid()]).await, "0 0");
    let unknown = refused(contribution_attempt(
        GoalId::generate(),
        id,
        add(place, "5"),
    ));
    let unknown = stored
        .goals
        .contribute(user, GoalId::generate(), unknown, at(1));
    assert_eq!(code(&unknown.await), Some("CONTRIBUTION_DATE_NOT_VALID"));

    let kept = stored.goals.contribute(user, goal, attempt(), at(1)).await;
    assert!(matches!(kept, Ok(Made::First(_))));
    stored.goals.close(user, goal, at(2)).await.unwrap();
    let repeat = stored
        .goals
        .contribute(user, goal, refused(attempt()), at(3));
    let Ok(Made::Repeat(repeat)) = repeat.await else {
        panic!("a repeat")
    };
    assert_eq!(repeat, stored.goals.find(user, goal).await.unwrap());
    assert_eq!(repeat.goal.state(), GoalState::Closed);
}

#[tokio::test]
async fn nothing_of_another_person_s_is_read_or_named() {
    let stored = Stored::start().await;
    let (ana, bea) = (stored.ledger.user().await, stored.ledger.user().await);
    let (mine, theirs) = (stored.account(ana).await, stored.account(bea).await);
    let their_coins = stored.investment(bea).await;
    let their_goal = stored.goal(bea, "100").await;
    let their_money = stored.add(bea, their_goal, theirs, "5").await;
    let goal = stored.goal(ana, "100").await;
    stored.add(ana, goal, mine, "5").await;
    let before = stored.goals.find(bea, their_goal).await.unwrap();

    // Their goal, by the path.
    let new = || contribution_attempt(their_goal, ContributionId::generate(), add(mine, "1"));
    let change = GoalChange {
        name: GoalName::parse("Mía").unwrap(),
        target: amount("1"),
        due_on: None,
    };
    let limit = PageLimit::DEFAULT;
    let store = &stored.goals;
    let refusals = [
        code(&store.find(ana, their_goal).await),
        code(&store.edit(ana, their_goal, change, TODAY, at(2)).await),
        code(&store.achieve(ana, their_goal, at(2)).await),
        code(&store.close(ana, their_goal, at(2)).await),
        code(&store.contribute(ana, their_goal, new(), at(2)).await),
        code(&store.contributions(ana, their_goal, limit, None).await),
        code(
            &store
                .delete_contribution(ana, their_goal, their_money, at(2))
                .await,
        ),
    ];
    assert_eq!(refusals, [Some("GOAL_NOT_FOUND"); 7]);
    let deleted = store.delete_contribution(ana, goal, their_money, at(2));
    assert_eq!(code(&deleted.await), Some("CONTRIBUTION_NOT_FOUND"));

    // Their places, by the body, which leave nothing behind, and their id.
    for new in [
        add(theirs, "1"),
        in_dollars(add(their_coins, "1"), "1"),
        add(PlaceId::Account(AccountId::generate()), "1"),
        in_dollars(add(PlaceId::Investment(InvestmentId::generate()), "1"), "1"),
    ] {
        let id = ContributionId::generate();
        let attempt = contribution_attempt(goal, id, new);
        let refused = store.contribute(ana, goal, attempt, at(2)).await;
        assert_eq!(code(&refused), Some("GOAL_PLACE_NOT_FOUND"));
        assert_eq!(stored.claims(&[id.as_uuid()]).await, "0 0");
    }
    for places in [(mine, theirs), (mine, their_coins)] {
        let attempt = move_attempt(goal, move_ids(), places, "1");
        let refused = store.move_money(ana, goal, attempt, at(2)).await;
        assert_eq!(code(&refused), Some("GOAL_PLACE_NOT_FOUND"));
    }
    let taken = contribution_attempt(goal, their_money, add(mine, "5"));
    let taken = store.contribute(ana, goal, taken, at(2)).await;
    assert_eq!(code(&taken), Some("RECORD_ID_TAKEN"));
    assert_eq!(store.set_aside(ana, &[theirs]).await.unwrap(), []);
    assert_eq!(stored.saved(ana, goal).await, "5.00");
    assert_eq!(store.find(bea, their_goal).await.unwrap(), before);
}

/// Gives the person `count` goals of 1 peso, closed or not.
async fn fill(stored: &Stored, user: UserId, count: usize, is_closed: bool) {
    let closed = if is_closed { "now()" } else { "NULL" };
    let fill = format!(
        "INSERT INTO barras.goals \
             (id, user_id, name, target, currency, achieved_by_hand, closed_at, created_at, \
              updated_at) \
         SELECT uuidv7(), ($1)[1], 'Meta', 1, 'COP', false, {closed}, now(), now() \
         FROM generate_series(1, {count})"
    );
    stored.ledger.run(&fill, &[user.as_uuid()]).await;
}

#[tokio::test]
async fn a_person_has_50_active_goals_and_1000_in_all() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let place = stored.account(user).await;
    let create = || {
        let attempt = goal_attempt(GoalId::generate(), new_goal("100"));
        stored.goals.create(user, attempt, at(1))
    };
    let goal = stored.goal(user, "10").await;
    let reaches = stored.add(user, goal, place, "10").await;
    fill(&stored, user, 49, false).await;
    // The achieved one leaves its place to another.
    assert_eq!(code(&create().await), None);
    assert_eq!(code(&create().await), Some("GOAL_LIMIT_REACHED"));

    // Nor does it take one back: neither by an edit nor by the deletion of what reached it.
    let raise = GoalChange {
        name: GoalName::parse("Viaje").unwrap(),
        target: amount("11"),
        due_on: None,
    };
    let raised = stored.goals.edit(user, goal, raise.clone(), TODAY, at(2));
    assert_eq!(code(&raised.await), Some("GOAL_LIMIT_REACHED"));
    let deleted = stored.goals.delete_contribution(user, goal, reaches, at(2));
    assert_eq!(code(&deleted.await), Some("GOAL_LIMIT_REACHED"));
    assert_eq!(stored.claims(&[reaches.as_uuid()]).await, "1 0");

    let close = "UPDATE barras.goals SET closed_at = now() \
                 WHERE user_id = ANY($1) AND name = 'Meta'";
    stored.ledger.run(close, &[user.as_uuid()]).await;
    let raised = stored.goals.edit(user, goal, raise, TODAY, at(2)).await;
    assert_eq!(raised.unwrap().goal.state(), GoalState::Active);
    fill(&stored, user, 1_000 - 51 - 1, true).await;
    fill(&stored, other, 1_000, true).await;
    assert_eq!(code(&create().await), None);
    assert_eq!(code(&create().await), Some("GOAL_LIMIT_REACHED"));
}

#[tokio::test]
async fn a_person_keeps_10000_contributions_over_every_goal_and_100000_records_deleted_lately() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let (place, wallet) = (stored.account(user).await, stored.account(user).await);
    let theirs = stored.account(other).await;
    let (goal, full) = (
        stored.goal(user, "100").await,
        stored.goal(user, "100").await,
    );
    let first = stored.add(user, goal, place, "5").await;
    let of_other = stored.goal(other, "100").await;
    for (goal, user, place, count) in [
        (full, user, place, 9_998),
        (of_other, other, theirs, 10_000),
    ] {
        let fill = format!(
            "INSERT INTO barras.goal_contributions \
                 (id, goal_id, user_id, account_id, kind, amount, occurred_at, created_at) \
             SELECT uuidv7(), ($1)[1], ($1)[2], ($1)[3], 'add', 0.01, now(), now() \
             FROM generate_series(1, {count})"
        );
        let ids = [goal.as_uuid(), user.as_uuid(), uuid_of(place)];
        stored.ledger.run(&fill, &ids).await;
    }
    let contribute = |minute| {
        let attempt = contribution_attempt(goal, ContributionId::generate(), add(place, "1"));
        stored.goals.contribute(user, goal, attempt, at(minute))
    };
    let relocate = |minute| {
        let attempt = move_attempt(goal, move_ids(), (place, wallet), "1");
        stored.goals.move_money(user, goal, attempt, at(minute))
    };

    // 9,999 are kept: a move is two more.
    assert_eq!(code(&relocate(2).await), Some("CONTRIBUTION_LIMIT_REACHED"));
    assert_eq!(code(&contribute(2).await), None);
    let refused = contribute(2).await;
    assert_eq!(code(&refused), Some("CONTRIBUTION_LIMIT_REACHED"));
    let deleted = stored.goals.delete_contribution(user, goal, first, at(3));
    assert_eq!(code(&deleted.await), None);
    assert_eq!(code(&contribute(3).await), None);

    // Of any kind, and no more once their claims expire.
    stored
        .ledger
        .run(
            "DELETE FROM barras.goal_contributions WHERE goal_id = ANY($1)",
            &[full.as_uuid()],
        )
        .await;
    let gone = "INSERT INTO barras.record_claims (id, user_id, kind, deleted_at) \
                SELECT uuidv7(), ($1)[1], 'transaction', to_timestamp(1800000000) \
                FROM generate_series(1, 99999)";
    stored.ledger.run(gone, &[user.as_uuid()]).await;
    let refused = contribute(4).await;
    assert_eq!(code(&refused), Some("CONTRIBUTION_LIMIT_REACHED"));
    assert_eq!(code(&contribute(92 * 24 * 60).await), None);
}

#[tokio::test]
async fn what_is_written_reads_back_at_the_bounds_of_the_clock_and_to_the_microsecond() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let place = stored.account(user).await;
    let now = datetime!(2026-12-25 12:00:00.123_456_789 UTC);
    let kept = datetime!(2026-12-25 12:00:00.123_456 UTC);
    let id = GoalId::generate();
    let new = NewGoal {
        due_on: Some(date!(9999 - 12 - 31)),
        ..new_goal("100")
    };
    let made = stored.goals.create(user, goal_attempt(id, new), now).await;
    let made = made.unwrap().into_record();
    assert_eq!((made.goal.created_at, made.goal.updated_at), (kept, kept));
    assert_eq!(made, stored.goals.find(user, id).await.unwrap());

    let bounds = [
        datetime!(9999-12-31 23:59:59.999_999 UTC),
        datetime!(1970-01-01 00:00 UTC),
        datetime!(1900-01-01 00:00 -5),
    ];
    for occurred_at in bounds {
        let mut new = add(place, "1");
        new.details.occurred_at = occurred_at;
        let attempt = contribution_attempt(id, ContributionId::generate(), new);
        stored
            .goals
            .contribute(user, id, attempt, now)
            .await
            .unwrap();
    }
    let page = stored
        .goals
        .contributions(user, id, PageLimit::DEFAULT, None);
    let read: Vec<OffsetDateTime> = page
        .await
        .unwrap()
        .items
        .iter()
        .map(|row| row.occurred_at)
        .collect();
    assert_eq!(read, bounds);

    let achieved = stored.goals.achieve(user, id, now).await.unwrap();
    assert_eq!(achieved.goal.achieved.unwrap().at, kept);
    assert_eq!(achieved, stored.goals.find(user, id).await.unwrap());
}

#[tokio::test]
async fn a_day_is_the_one_it_is_in_the_zone() {
    let stored = Stored::start().await;
    let midnight = datetime!(2026-12-25 05:00 UTC);
    for (zone, at, day) in [
        (TimeZone::DEFAULT, midnight, date!(2026 - 12 - 25)),
        (
            TimeZone::DEFAULT,
            midnight - Duration::MICROSECOND,
            date!(2026 - 12 - 24),
        ),
        (
            TimeZone::parse("Asia/Tokyo").unwrap(),
            datetime!(2026-12-24 15:00 UTC),
            date!(2026 - 12 - 25),
        ),
    ] {
        assert_eq!(stored.goals.day_in(&zone, at).await.unwrap(), day);
    }
}

#[tokio::test]
async fn amounts_near_10_to_the_18_add_up_to_the_cent_and_none_passes_it() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let (place, wallet) = (stored.account(user).await, stored.account(user).await);
    let largest = "999999999999999999.99";
    let goals = [
        stored.goal(user, largest).await,
        stored.goal(user, largest).await,
    ];
    for goal in goals {
        stored.add(user, goal, place, "999999999999999999.97").await;
        stored.add(user, goal, wallet, "0.01").await;
        for place in [place, wallet] {
            let attempt =
                contribution_attempt(goal, ContributionId::generate(), add(place, "0.02"));
            let refused = stored.goals.contribute(user, goal, attempt, at(2)).await;
            assert_eq!(code(&refused), Some("GOAL_MONEY_OUT_OF_RANGE"));
        }
        assert_eq!(stored.saved(user, goal).await, "999999999999999999.98");
    }

    let [active] = stored.goals.active(user).await.unwrap()[..] else {
        panic!("one currency")
    };
    assert_eq!(active.count, 2);
    let sums = [active.saved, active.targets].map(|sum| sum.amount().to_string());
    assert_eq!(sums, ["1999999999999999999.96", "1999999999999999999.98"]);
    let set_aside = stored.goals.set_aside(user, &[place]).await.unwrap();
    let amount = set_aside[0].amount.amount().to_string();
    assert_eq!(amount, "1999999999999999999.94");
}

// A seed's rows have no claim.
#[tokio::test]
async fn a_record_with_no_claim_holds_its_id_and_a_deletion_claims_it() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let place = stored.account(user).await;
    let goal = stored.goal(user, "100").await;
    let id = stored.add(user, goal, place, "5").await;
    let ids = [goal.as_uuid(), id.as_uuid()];
    let forget = "DELETE FROM barras.record_claims WHERE id = ANY($1)";
    stored.ledger.run(forget, &ids).await;

    let again = goal_attempt(goal, new_goal("100"));
    let again = stored.goals.create(user, again, at(2)).await;
    assert_eq!(code(&again), Some("RECORD_ID_TAKEN"));
    let again = contribution_attempt(goal, id, add(place, "5"));
    let again = stored.goals.contribute(user, goal, again, at(2)).await;
    assert_eq!(code(&again), Some("RECORD_ID_TAKEN"));
    assert_eq!(stored.claims(&ids).await, "0 0");

    let deleted = stored.goals.delete_contribution(user, goal, id, at(3));
    assert_eq!(code(&deleted.await), None);
    assert_eq!(stored.claims(&ids).await, "0 1");
}

/// The SQLSTATE and the constraint that refuse a row of `table`, whose `columns` hold what they do but
/// for the ones that `set` names.
async fn refusal(
    stored: &Stored,
    table: &str,
    columns: &[(&str, String)],
    set: &[(&str, &str)],
) -> Option<(String, String)> {
    let value = |(column, value): &(&str, String)| {
        let changed = set.iter().find(|(changed, _)| changed == column);
        changed.map_or_else(|| value.clone(), |(_, changed)| (*changed).to_owned())
    };
    let names: Vec<&str> = columns.iter().map(|(column, _)| *column).collect();
    let values: Vec<String> = columns.iter().map(value).collect();
    let statement = format!(
        "INSERT INTO barras.{table} (id, {}) VALUES (uuidv7(), {})",
        names.join(", "),
        values.join(", ")
    );
    stored.ledger.refusal(statement).await
}

#[tokio::test]
async fn the_table_of_goals_takes_what_the_domain_does_and_nothing_else() {
    let stored = Stored::start().await;
    let user = stored.ledger.user().await;
    let columns = [
        ("user_id", format!("'{user}'")),
        ("name", "'Viaje'".to_owned()),
        ("target", "1".to_owned()),
        ("currency", "'COP'".to_owned()),
        ("due_on", "NULL".to_owned()),
        ("achieved_at", "NULL".to_owned()),
        ("achieved_by_hand", "false".to_owned()),
        ("created_at", "now()".to_owned()),
        ("updated_at", "now()".to_owned()),
    ];
    let check = |name: &str| Some(("23514".to_owned(), format!("goals_{name}_check")));
    let (longest, long) = (
        format!("'{}'", "ñ".repeat(60)),
        format!("'{}'", "ñ".repeat(61)),
    );
    for (set, expected) in [
        (vec![("name", longest.as_str())], None),
        (vec![("name", long.as_str())], check("name")),
        (vec![("name", "''")], check("name")),
        (vec![("name", "' Viaje'")], check("name")),
        (vec![("name", "E'Via\\nje'")], check("name")),
        (vec![("target", "999999999999999999.99")], None),
        (vec![("target", "0")], check("target")),
        (vec![("target", "'NaN'")], check("target")),
        (vec![("due_on", "'9999-12-31'")], None),
        (vec![("due_on", "'10000-01-01'")], check("due_on")),
        (vec![("due_on", "'infinity'")], check("due_on")),
        (vec![("due_on", "'-infinity'")], check("due_on")),
        (
            vec![("achieved_by_hand", "true")],
            check("by_hand_is_achieved"),
        ),
        (
            vec![("achieved_by_hand", "true"), ("achieved_at", "now()")],
            None,
        ),
        (
            vec![("currency", "'XXX'")],
            Some(("23503".to_owned(), "goals_currency_fkey".to_owned())),
        ),
    ] {
        let refused = refusal(&stored, "goals", &columns, &set).await;
        assert_eq!(refused, expected, "{set:?}");
    }
}

#[tokio::test]
async fn the_table_of_contributions_takes_what_the_domain_does_and_nothing_else() {
    let stored = Stored::start().await;
    let (user, other) = (stored.ledger.user().await, stored.ledger.user().await);
    let quoted = |place| format!("'{}'", uuid_of(place));
    let account = quoted(stored.account(user).await);
    let investment = quoted(stored.investment(user).await);
    let (their_account, their_investment) = (
        quoted(stored.account(other).await),
        quoted(stored.investment(other).await),
    );
    let goal = format!("'{}'", stored.goal(user, "100").await);
    let their_goal = format!("'{}'", stored.goal(other, "100").await);
    let columns = [
        ("user_id", format!("'{user}'")),
        ("goal_id", goal),
        ("kind", "'add'".to_owned()),
        ("amount", "1".to_owned()),
        ("account_id", account.clone()),
        ("investment_id", "NULL".to_owned()),
        ("place_amount", "NULL".to_owned()),
        ("move_id", "NULL".to_owned()),
        ("occurred_at", "now()".to_owned()),
        ("created_at", "now()".to_owned()),
    ];
    let refused = |code: &str, name: &str| {
        let name = format!("goal_contributions_{name}");
        Some((code.to_owned(), name))
    };
    let check = |name: &str| refused("23514", &format!("{name}_check"));
    let key = |name: &str| refused("23503", &format!("{name}_fkey"));
    let one_move = "'01900000-0000-7000-8000-0000000000a1'";
    for (set, expected) in [
        (vec![("kind", "'take_back'")], None),
        (vec![("kind", "'move'")], check("kind")),
        (vec![("amount", "999999999999999999.99")], None),
        (vec![("amount", "0")], check("amount")),
        (vec![("amount", "'NaN'")], check("amount")),
        (vec![("place_amount", "0.01")], None),
        (vec![("place_amount", "0")], check("place_amount")),
        (vec![("occurred_at", "'1900-01-01 00:00:00-05'")], None),
        (
            vec![("occurred_at", "'1899-12-31 23:59:59-05'")],
            check("occurred_at"),
        ),
        (vec![("occurred_at", "'infinity'")], check("occurred_at")),
        (vec![("account_id", "NULL")], check("one_place")),
        (
            vec![("investment_id", investment.as_str())],
            check("one_place"),
        ),
        (
            vec![
                ("account_id", "NULL"),
                ("investment_id", investment.as_str()),
            ],
            None,
        ),
        (vec![("goal_id", their_goal.as_str())], key("goal")),
        (vec![("account_id", their_account.as_str())], key("account")),
        (
            vec![
                ("account_id", "NULL"),
                ("investment_id", their_investment.as_str()),
            ],
            key("investment"),
        ),
        (vec![("move_id", one_move)], None),
        (vec![("move_id", one_move), ("kind", "'take_back'")], None),
        (
            vec![("move_id", one_move)],
            refused("23505", "move_id_kind_key"),
        ),
    ] {
        let refused = refusal(&stored, "goal_contributions", &columns, &set).await;
        assert_eq!(refused, expected, "{set:?}");
    }
}

#[tokio::test]
async fn a_database_that_does_not_answer_is_the_code_of_an_outage() {
    let url = format!(
        "postgres://barras:barras@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    // One connection each, so that every wait is for the closed port alone.
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(1).unwrap());
    let store = GoalRepository::new(&pools);
    let (user, goal) = (UserId::generate(), GoalId::generate());
    let place = PlaceId::Account(AccountId::generate());
    let other = PlaceId::Account(AccountId::generate());
    let change = GoalChange {
        name: GoalName::parse("Viaje").unwrap(),
        target: amount("1"),
        due_on: None,
    };
    let id = ContributionId::generate();
    let contribution = contribution_attempt(goal, id, add(place, "1"));
    let relocation = move_attempt(goal, move_ids(), (place, other), "1");
    let limit = PageLimit::DEFAULT;
    let active = GoalState::Active;
    let creation = goal_attempt(goal, new_goal("1"));

    let reads = tokio::join!(
        async { code(&store.day_in(&TimeZone::DEFAULT, at(0)).await) },
        async { code(&store.find(user, goal).await) },
        async { code(&store.list(user, active, limit, None).await) },
        async { code(&store.active(user).await) },
        async { code(&store.set_aside(user, &[place]).await) },
        async { code(&store.contributions(user, goal, limit, None).await) },
    );
    let writes = tokio::join!(
        async { code(&store.create(user, creation, at(0)).await) },
        async { code(&store.edit(user, goal, change, TODAY, at(0)).await) },
        async { code(&store.achieve(user, goal, at(0)).await) },
        async { code(&store.close(user, goal, at(0)).await) },
        async { code(&store.contribute(user, goal, contribution, at(0)).await) },
        async { code(&store.move_money(user, goal, relocation, at(0)).await) },
        async { code(&store.delete_contribution(user, goal, id, at(0)).await) },
    );
    let down = Some("GOALS_UNAVAILABLE");
    assert_eq!(reads, (down, down, down, down, down, down));
    assert_eq!(writes, (down, down, down, down, down, down, down));
}
