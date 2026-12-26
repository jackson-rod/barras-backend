//! The rules of BAR-50 spec §3.2 to §3.5, on the domain alone.

use barras_kernel::AppError;
use time::Duration;
use time::macros::date;

use super::*;
use crate::domain::amount::tests::{amount, figure};
use crate::domain::contribution::{MoveDetails, MovePlaces};
use crate::domain::goal::tests::{MADE, goal, new_goal};
use crate::domain::name::GoalName;
use crate::domain::place::{AccountId, InvestmentId};

mod random;

const TODAY: Date = date!(2026 - 12 - 25);
const LARGEST: &str = "999999999999999999.99";

const COUNTS: ContributionCounts = ContributionCounts {
    kept: 0,
    deleted: 0,
};

/// A goal, with every row of its contributions, as the store keeps them.
#[derive(Debug, Clone)]
struct Book {
    saved: SavedGoal,
    rows: Vec<Contribution>,
    now: OffsetDateTime,
}

/// A place and its currency.
type At = (PlaceId, Currency);

fn account(currency: Currency) -> At {
    (PlaceId::Account(AccountId::generate()), currency)
}

fn investment(currency: Currency) -> At {
    (PlaceId::Investment(InvestmentId::generate()), currency)
}

fn new(kind: ContributionKind, at: At, money: &str, in_place: Option<&str>) -> NewContribution {
    NewContribution {
        details: ContributionDetails {
            kind,
            amount: amount(money),
            place: at.0,
            place_amount: in_place.map(amount),
            occurred_at: MADE,
        },
        place_currency: at.1,
    }
}

fn moving(from: At, to: At, money: &str, sides: [Option<&str>; 2]) -> NewMove {
    NewMove {
        details: MoveDetails {
            places: MovePlaces::new(from.0, to.0).unwrap(),
            amount: amount(money),
            from_amount: sides[0].map(amount),
            to_amount: sides[1].map(amount),
            occurred_at: MADE,
        },
        from_currency: from.1,
        to_currency: to.1,
    }
}

fn change(target: &str, due_on: Option<Date>) -> GoalChange {
    GoalChange {
        name: GoalName::parse("Otro viaje").unwrap(),
        target: amount(target),
        due_on,
    }
}

impl Book {
    /// A goal in pesos with nothing saved.
    fn of(target: &str) -> Self {
        Self {
            saved: SavedGoal {
                goal: goal(target),
                held: vec![],
            },
            rows: vec![],
            now: MADE,
        }
    }

    /// Writes a minute after the last write, and answers the code that refuses it.
    fn write(&mut self, write: Write<'_>) -> Result<(), &'static str> {
        self.now += Duration::minutes(1);
        let deleted: Vec<ContributionId> = match write {
            Write::Delete { rows, .. } => rows.iter().map(|row| row.id).collect(),
            _ => vec![],
        };
        let written = apply(self.saved.clone(), write, self.now).map_err(|error| error.code())?;
        self.saved = written.saved;
        self.rows.retain(|row| !deleted.contains(&row.id));
        self.rows.extend(written.rows);
        Ok(())
    }

    fn contribute(&mut self, new: &NewContribution) -> Result<ContributionId, &'static str> {
        let id = ContributionId::generate();
        self.write(Write::Contribute {
            id,
            new,
            counts: COUNTS,
        })?;
        Ok(id)
    }

    fn add(
        &mut self,
        at: At,
        money: &str,
        there: Option<&str>,
    ) -> Result<ContributionId, &'static str> {
        self.contribute(&new(ContributionKind::Add, at, money, there))
    }

    fn take(
        &mut self,
        at: At,
        money: &str,
        there: Option<&str>,
    ) -> Result<ContributionId, &'static str> {
        self.contribute(&new(ContributionKind::TakeBack, at, money, there))
    }

    fn relocate(&mut self, new: &NewMove) -> Result<MoveIds, &'static str> {
        let ids = MoveIds::new(ContributionId::generate(), ContributionId::generate()).unwrap();
        self.write(Write::Move {
            ids,
            new,
            counts: COUNTS,
        })?;
        Ok(ids)
    }

    /// Deletes the contribution, with the other half of its move.
    fn delete_among(&mut self, id: ContributionId, active: usize) -> Result<(), &'static str> {
        let move_id = self.row(id).move_id;
        let rows = self.rows.iter();
        let rows = rows.filter(|row| row.id == id || (move_id.is_some() && row.move_id == move_id));
        let rows: Vec<Contribution> = rows.cloned().collect();
        self.write(Write::Delete {
            rows: &rows,
            active_goals: active,
        })
    }

    fn delete(&mut self, id: ContributionId) -> Result<(), &'static str> {
        self.delete_among(id, 0)
    }

    fn edit(&mut self, change: &GoalChange) -> Result<(), &'static str> {
        self.write(Write::Edit {
            change,
            today: TODAY,
            active_goals: 0,
        })
    }

    fn row(&self, id: ContributionId) -> &Contribution {
        self.rows.iter().find(|row| row.id == id).unwrap()
    }

    fn state(&self) -> GoalState {
        self.saved.goal.state()
    }

    /// What it has in a place, in the goal's currency and in the place's.
    fn there(&self, at: At) -> Option<(String, String)> {
        let mut held = self.saved.held.iter();
        let held = held.find(|held| held.place == at.0)?;
        let text = |amount: Amount| amount.amount().to_string();
        Some((text(held.amount), text(held.in_place)))
    }
}

fn both(in_goal: &str, in_place: &str) -> Option<(String, String)> {
    Some((in_goal.to_owned(), in_place.to_owned()))
}

#[test]
fn a_goal_opens_while_the_person_may_have_one_more() {
    let id = GoalId::generate();
    let counts = |active| GoalCounts {
        active,
        all: active,
    };
    let opened = open(id, new_goal("100"), counts(49), MADE).unwrap();
    assert_eq!((opened.id, opened.state()), (id, GoalState::Active));
    let refused = open(id, new_goal("100"), counts(50), MADE).unwrap_err();
    assert_eq!(refused.code(), "GOAL_LIMIT_REACHED");
}

#[test]
fn an_add_and_a_take_back_change_what_is_saved_and_nothing_of_the_goal() {
    let mut book = Book::of("100");
    let before = book.saved.goal.clone();
    let (bank, cdt) = (account(Currency::COP), investment(Currency::COP));
    let id = book.add(bank, "30", None).unwrap();
    book.add(cdt, "20", None).unwrap();
    book.take(bank, "10", None).unwrap();

    assert_eq!(book.saved.saved(), figure("40"));
    assert_eq!(book.there(bank), both("20.00", "20.00"));
    assert_eq!(book.there(cdt), both("20.00", "20.00"));
    assert_eq!(book.saved.goal, before);
    let kept = Contribution {
        id,
        goal: before.id,
        kind: ContributionKind::Add,
        amount: amount("30"),
        place: bank.0,
        place_amount: None,
        move_id: None,
        occurred_at: MADE,
        created_at: MADE + Duration::minutes(1),
    };
    assert_eq!(book.row(id), &kept);
}

#[test]
fn no_more_comes_out_of_a_place_than_the_goal_has_there() {
    let mut book = Book::of("100");
    let (bank, empty) = (account(Currency::COP), account(Currency::COP));
    book.add(bank, "30", None).unwrap();
    assert_eq!(book.take(bank, "30.01", None), Err("GOAL_MONEY_NOT_THERE"));
    assert_eq!(book.take(empty, "1", None), Err("GOAL_MONEY_NOT_THERE"));
    let taken = moving(empty, bank, "1", [None, None]);
    assert_eq!(book.relocate(&taken), Err("GOAL_MONEY_NOT_THERE"));
    assert_eq!(book.saved.saved(), figure("30"));
    book.take(bank, "30", None).unwrap();
    assert_eq!(book.saved.held, []);
}

#[test]
fn between_two_currencies_the_money_is_written_in_both_and_only_then() {
    let mut book = Book::of("1000");
    let (pesos, dollars) = (account(Currency::COP), account(Currency::USD));
    let refused = Err("CONVERTED_AMOUNT_NOT_VALID");
    assert_eq!(book.add(pesos, "400", Some("400")), refused);
    assert_eq!(book.add(dollars, "400", None), refused);
    book.add(dollars, "400", Some("0.10")).unwrap();
    assert_eq!(book.there(dollars), both("400.00", "0.10"));
    assert_eq!(book.take(dollars, "400", None), refused);
    for sides in [[None, None], [Some("0.05"), Some("1")], [None, Some("1")]] {
        let moved = moving(dollars, pesos, "200", sides);
        assert_eq!(book.relocate(&moved), Err("CONVERTED_AMOUNT_NOT_VALID"));
    }
}

#[test]
fn a_write_leaves_a_place_over_0_in_both_currencies_or_at_0_in_both() {
    let mut book = Book::of("1000");
    let dollars = account(Currency::USD);
    book.add(dollars, "400", Some("0.10")).unwrap();
    // Less than all the pesos would take every dollar, or more.
    for all in ["0.10", "0.11"] {
        assert_eq!(
            book.take(dollars, "399", Some(all)),
            Err("GOAL_MONEY_NOT_THERE")
        );
    }
    book.take(dollars, "399", Some("0.09")).unwrap();
    assert_eq!(book.there(dollars), both("1.00", "0.01"));
}

#[test]
fn taking_back_all_that_is_left_takes_all_there_is_in_the_place_whatever_was_written() {
    for written in ["0.01", "0.10", "7000"] {
        let (dollars, bank) = (account(Currency::USD), account(Currency::COP));
        let mut book = Book::of("1000");
        book.add(dollars, "400", Some("0.10")).unwrap();
        let mut moved = book.clone();

        let id = book.take(dollars, "400", Some(written)).unwrap();
        assert_eq!(book.row(id).place_amount, Some(amount("0.10")));
        assert_eq!(book.saved.held, []);

        let new = moving(dollars, bank, "400", [Some(written), None]);
        let ids = moved.relocate(&new).unwrap();
        assert_eq!(moved.row(ids.from()).place_amount, Some(amount("0.10")));
        assert_eq!(moved.there(dollars), None);
        assert_eq!(moved.there(bank), both("400.00", "400.00"));
    }
}

#[test]
fn a_move_is_a_take_back_and_an_add_that_share_it_and_keeps_what_is_saved() {
    let mut book = Book::of("100");
    let (bank, bitcoin) = (account(Currency::COP), investment(Currency::USD));
    book.add(bank, "60", None).unwrap();
    let ids = book
        .relocate(&moving(bank, bitcoin, "40", [None, Some("0.01")]))
        .unwrap();

    assert_eq!(book.saved.saved(), figure("60"));
    assert_eq!(book.there(bank), both("20.00", "20.00"));
    assert_eq!(book.there(bitcoin), both("40.00", "0.01"));
    let shown = |id| {
        let row = book.row(id);
        (row.kind, row.place, row.move_id)
    };
    let move_id = Some(ids.move_id());
    assert_eq!(
        shown(ids.from()),
        (ContributionKind::TakeBack, bank.0, move_id)
    );
    assert_eq!(shown(ids.to()), (ContributionKind::Add, bitcoin.0, move_id));

    book.delete(ids.to()).unwrap();
    assert_eq!(book.rows.len(), 1);
    assert_eq!(book.there(bank), both("60.00", "60.00"));
    assert_eq!(book.there(bitcoin), None);
}

#[test]
fn a_deletion_that_would_leave_less_than_nothing_is_refused() {
    let mut book = Book::of("100");
    let (bank, dollars) = (account(Currency::COP), account(Currency::USD));
    let first = book.add(bank, "30", None).unwrap();
    book.take(bank, "10", None).unwrap();
    assert_eq!(book.delete(first), Err("GOAL_MONEY_NOT_THERE"));

    // Its pesos are all there, and more dollars than it brought: one would be left at 0 alone.
    let one = book.add(dollars, "20", Some("5")).unwrap();
    book.add(dollars, "20", Some("5")).unwrap();
    book.take(dollars, "20", Some("4")).unwrap();
    assert_eq!(book.delete(one), Err("GOAL_MONEY_NOT_THERE"));

    let ids = book.relocate(&moving(bank, dollars, "20", [None, Some("1")]));
    let ids = ids.unwrap();
    book.take(dollars, "30", Some("6")).unwrap();
    assert_eq!(book.delete(ids.from()), Err("GOAL_MONEY_NOT_THERE"));
}

#[test]
fn no_amount_of_a_goal_reaches_10_to_the_18() {
    let refused = "GOAL_MONEY_OUT_OF_RANGE";
    let (bank, other, dollars) = (
        account(Currency::COP),
        account(Currency::COP),
        account(Currency::USD),
    );
    let mut book = Book::of(LARGEST);
    book.add(bank, "999999999999999999.98", None).unwrap();
    // In one place, and in two, whose sum is what passes.
    assert_eq!(book.add(bank, "0.02", None), Err(refused));
    assert_eq!(book.add(other, "0.02", None), Err(refused));
    assert_eq!(book.state(), GoalState::Active);

    // In the place's currency, of an add and of a move.
    let mut book = Book::of("100");
    book.add(dollars, "1", Some(LARGEST)).unwrap();
    assert_eq!(book.add(dollars, "1", Some("0.01")), Err(refused));
    book.add(bank, "1", None).unwrap();
    let moved = moving(bank, dollars, "1", [None, Some("0.01")]);
    assert_eq!(book.relocate(&moved), Err(refused));

    // The deletion of a take-back brings the money back.
    let mut book = Book::of(LARGEST);
    book.add(bank, "999999999999999999.98", None).unwrap();
    let taken = book.take(bank, "1", None).unwrap();
    book.add(bank, "1", None).unwrap();
    book.add(bank, "0.01", None).unwrap();
    assert_eq!(book.state(), GoalState::Achieved);
    assert_eq!(book.delete(taken), Err(refused));
}

#[test]
fn the_contribution_that_reaches_the_target_achieves_the_goal_at_the_server_s_time() {
    for (last, reaches) in [("39.99", false), ("40", true), ("41", true)] {
        let mut book = Book::of("100");
        let bank = account(Currency::COP);
        book.add(bank, "60", None).unwrap();
        book.add(bank, last, None).unwrap();
        let achieved = reaches.then_some(Achievement {
            at: MADE + Duration::minutes(2),
            by_hand: false,
        });
        assert_eq!(book.saved.goal.achieved, achieved);
        let updated_at = achieved.map_or(MADE, |achieved| achieved.at);
        assert_eq!(book.saved.goal.updated_at, updated_at);
    }
}

#[test]
fn an_achieved_goal_takes_no_money_and_gives_it_back_and_moves_it_achieved_still() {
    let mut book = Book::of("100");
    let (bank, other) = (account(Currency::COP), account(Currency::COP));
    book.add(bank, "100", None).unwrap();
    let achieved = book.saved.goal.achieved;

    assert_eq!(book.add(bank, "1", None), Err("GOAL_ACHIEVED"));
    let ids = book.relocate(&moving(bank, other, "50", [None, None]));
    let ids = ids.unwrap();
    book.delete(ids.to()).unwrap();
    let taken = book.take(bank, "70", None).unwrap();
    assert_eq!(book.saved.saved(), figure("30"));
    let ids = book.relocate(&moving(bank, other, "10", [None, None]));
    // Short of the target now, and still the deletion of a move changes no state.
    book.delete(ids.unwrap().from()).unwrap();
    book.delete(taken).unwrap();
    assert_eq!(book.saved.goal.achieved, achieved);
}

#[test]
fn the_person_achieves_a_goal_by_hand_once() {
    let mut book = Book::of("100");
    book.write(Write::Achieve).unwrap();
    let first = book.saved.goal.clone();
    let achievement = Achievement {
        at: MADE + Duration::minutes(1),
        by_hand: true,
    };
    assert_eq!(first.achieved, Some(achievement));
    book.write(Write::Achieve).unwrap();
    assert_eq!(book.saved.goal, first);
}

#[test]
fn a_goal_achieved_by_itself_stays_so_when_the_person_says_it_too() {
    let mut book = Book::of("100");
    book.add(account(Currency::COP), "100", None).unwrap();
    let first = book.saved.goal.clone();
    book.write(Write::Achieve).unwrap();
    assert_eq!(book.saved.goal, first);
}

#[test]
fn undoing_an_add_makes_a_goal_active_again_when_it_falls_short_unless_marked_by_hand() {
    let bank = account(Currency::COP);
    // Short of the target, and still at it.
    for (target, state) in [("100", GoalState::Active), ("60", GoalState::Achieved)] {
        let mut book = Book::of("60");
        let first = book.add(bank, "50", None).unwrap();
        // One more than the target takes, in the contribution that reaches it.
        book.add(bank, "60", None).unwrap();
        book.saved.goal.target = amount(target);
        book.delete(first).unwrap();
        assert_eq!(book.state(), state);
    }

    let mut book = Book::of("100");
    let first = book.add(bank, "50", None).unwrap();
    book.write(Write::Achieve).unwrap();
    book.delete(first).unwrap();
    assert_eq!(book.state(), GoalState::Achieved);
}

#[test]
fn undoing_a_take_back_achieves_a_goal_whose_target_it_reaches() {
    let mut book = Book::of("100");
    let bank = account(Currency::COP);
    book.add(bank, "60", None).unwrap();
    let taken = book.take(bank, "30", None).unwrap();
    book.add(bank, "50", None).unwrap();
    assert_eq!(book.state(), GoalState::Active);
    book.delete(taken).unwrap();
    let achievement = Achievement {
        at: MADE + Duration::minutes(4),
        by_hand: false,
    };
    assert_eq!(book.saved.goal.achieved, Some(achievement));
}

#[test]
fn undoing_a_take_back_leaves_an_achieved_goal_achieved_though_it_is_short() {
    let mut book = Book::of("100");
    let bank = account(Currency::COP);
    book.add(bank, "100", None).unwrap();
    book.take(bank, "50", None).unwrap();
    let taken = book.take(bank, "10", None).unwrap();
    book.delete(taken).unwrap();
    assert_eq!(book.saved.saved(), figure("50"));
    assert_eq!(book.state(), GoalState::Achieved);
}

#[test]
fn a_goal_left_at_its_target_keeps_the_day_it_was_achieved() {
    let mut book = Book::of("100");
    let bank = account(Currency::COP);
    let first = book.add(bank, "20", None).unwrap();
    book.add(bank, "100", None).unwrap();
    let achieved = book.saved.goal.achieved;
    assert!(achieved.is_some());
    book.delete(first).unwrap();
    assert_eq!(book.saved.goal.achieved, achieved);

    let mut book = Book::of("100");
    book.add(bank, "120", None).unwrap();
    let achieved = book.saved.goal.achieved;
    let raised = change("120", None);
    let edit = Write::Edit {
        change: &raised,
        today: TODAY,
        active_goals: 0,
    };
    book.write(edit).unwrap();
    assert_eq!(book.saved.goal.achieved, achieved);
}

#[test]
fn the_money_of_a_goal_is_in_at_most_20_places() {
    let mut book = Book::of("1000");
    let places: Vec<At> = (0..20).map(|_| account(Currency::COP)).collect();
    for place in &places {
        book.add(*place, "2", None).unwrap();
    }
    let another = investment(Currency::COP);
    let full = Err("GOAL_PLACE_LIMIT_REACHED");
    assert_eq!(book.add(another, "1", None).map(drop), full);
    let part = moving(places[0], another, "1", [None, None]);
    assert_eq!(book.relocate(&part).map(drop), full);
    // One it is in already takes more, and all of it moves to another.
    book.add(places[0], "1", None).unwrap();
    let whole = moving(places[0], another, "3", [None, None]);
    book.relocate(&whole).unwrap();
    let taken = book.take(another, "3", None).unwrap();
    book.add(account(Currency::COP), "1", None).unwrap();
    assert_eq!(book.delete(taken).map(drop), full);
    assert_eq!(book.saved.held.len(), 20);
}

#[test]
fn a_goal_becomes_active_again_only_while_the_person_has_under_50() {
    let mut book = Book::of("100");
    let id = book.add(account(Currency::COP), "100", None).unwrap();
    assert_eq!(book.delete_among(id, 50), Err("GOAL_LIMIT_REACHED"));
    let raised = change("200", None);
    let edit = |active_goals| Write::Edit {
        change: &raised,
        today: TODAY,
        active_goals,
    };
    assert_eq!(book.write(edit(50)), Err("GOAL_LIMIT_REACHED"));
    assert_eq!(book.state(), GoalState::Achieved);
    let mut undone = book.clone();
    undone.delete_among(id, 49).unwrap();
    book.write(edit(49)).unwrap();
    assert_eq!(
        (book.state(), undone.state()),
        (GoalState::Active, GoalState::Active)
    );

    // An active goal is among the 50 already.
    book.write(edit(50)).unwrap();
    let mut active = Book::of("100");
    let id = active.add(account(Currency::COP), "1", None).unwrap();
    active.delete_among(id, 50).unwrap();
}

#[test]
fn an_edit_changes_the_name_the_target_and_the_date() {
    let mut book = Book::of("100");
    let new = change("300", Some(date!(2027 - 01 - 01)));
    book.edit(&new).unwrap();
    let edited = &book.saved.goal;
    assert_eq!(
        (&edited.name, edited.target, edited.due_on),
        (&new.name, new.target, new.due_on)
    );
    assert_eq!(edited.updated_at, MADE + Duration::minutes(1));
}

#[test]
fn the_edit_of_the_target_moves_a_goal_between_active_and_achieved() {
    let saving = |target: &str| {
        let mut book = Book::of(target);
        book.add(account(Currency::COP), "60", None).unwrap();
        book
    };
    // Lowered to what is saved, or under it.
    for target in ["60", "59"] {
        let mut book = saving("100");
        book.edit(&change(target, None)).unwrap();
        assert!(
            book.saved
                .goal
                .achieved
                .is_some_and(|achieved| !achieved.by_hand)
        );
    }
    // Raised above it, and raised to it.
    for (target, state) in [("60.01", GoalState::Active), ("60", GoalState::Achieved)] {
        let mut book = saving("50");
        book.edit(&change(target, None)).unwrap();
        assert_eq!(book.state(), state);
    }
}

#[test]
fn a_goal_marked_by_hand_stays_achieved_until_its_target_is_raised() {
    let mut book = Book::of("100");
    book.add(account(Currency::COP), "60", None).unwrap();
    book.write(Write::Achieve).unwrap();
    // Its name alone, and a target lowered that is still above what is saved.
    for target in ["100", "90"] {
        book.edit(&change(target, None)).unwrap();
        assert!(
            book.saved
                .goal
                .achieved
                .is_some_and(|achieved| achieved.by_hand)
        );
    }
    book.edit(&change("95", None)).unwrap();
    assert_eq!(book.saved.goal.achieved, None);
}

#[test]
fn an_achieved_goal_with_money_taken_back_stays_so_through_an_edit_of_its_name() {
    let mut book = Book::of("100");
    let bank = account(Currency::COP);
    book.add(bank, "100", None).unwrap();
    book.take(bank, "80", None).unwrap();
    book.edit(&change("100", None)).unwrap();
    assert_eq!(book.state(), GoalState::Achieved);
}

#[test]
fn a_date_gone_by_may_stay_and_a_new_one_is_after_today() {
    let gone_by = Some(date!(2026 - 12 - 10));
    let mut book = Book::of("100");
    book.saved.goal.due_on = gone_by;
    book.edit(&change("100", gone_by)).unwrap();
    for day in [date!(2026 - 12 - 11), TODAY] {
        assert_eq!(
            book.edit(&change("100", Some(day))),
            Err("GOAL_DATE_NOT_VALID")
        );
    }
    book.edit(&change("100", None)).unwrap();
    assert_eq!(book.saved.goal.due_on, None);
}

#[test]
fn a_closed_goal_takes_nothing_and_is_closed_as_the_first_time_left_it() {
    for achieved in [false, true] {
        let mut book = Book::of("100");
        let bank = account(Currency::COP);
        let id = book.add(bank, "60", None).unwrap();
        if achieved {
            book.write(Write::Achieve).unwrap();
        }
        book.write(Write::Close).unwrap();
        let closed = book.saved.clone();
        assert_eq!(closed.goal.closed_at, Some(book.now));
        assert_eq!(closed.goal.updated_at, book.now);
        assert_eq!(closed.goal.achieved.is_some(), achieved);

        let refused = "GOAL_CLOSED";
        assert_eq!(book.add(bank, "1", None), Err(refused));
        assert_eq!(book.take(bank, "1", None), Err(refused));
        let moved = moving(bank, account(Currency::COP), "1", [None, None]);
        assert_eq!(book.relocate(&moved), Err(refused));
        assert_eq!(book.delete(id), Err(refused));
        assert_eq!(book.edit(&change("100", None)), Err(refused));
        assert_eq!(book.write(Write::Achieve), Err(refused));
        book.write(Write::Close).unwrap();
        assert_eq!(book.saved, closed);
    }
}

#[test]
fn a_person_keeps_10000_contributions_and_a_move_makes_two() {
    let mut book = Book::of("100");
    let bank = account(Currency::COP);
    book.add(bank, "50", None).unwrap();
    let add = new(ContributionKind::Add, bank, "1", None);
    let moved = moving(bank, account(Currency::COP), "1", [None, None]);
    let ids = MoveIds::new(ContributionId::generate(), ContributionId::generate()).unwrap();
    for (kept, deleted, one, two) in [
        (9_998, 0, None, None),
        (9_999, 0, None, Some("CONTRIBUTION_LIMIT_REACHED")),
        (
            0,
            limits::DELETED_LIMIT,
            Some("CONTRIBUTION_LIMIT_REACHED"),
            Some("CONTRIBUTION_LIMIT_REACHED"),
        ),
    ] {
        let counts = ContributionCounts { kept, deleted };
        let contributed = book.clone().write(Write::Contribute {
            id: ContributionId::generate(),
            new: &add,
            counts,
        });
        let moved = book.clone().write(Write::Move {
            ids,
            new: &moved,
            counts,
        });
        assert_eq!((contributed.err(), moved.err()), (one, two));
    }
}
