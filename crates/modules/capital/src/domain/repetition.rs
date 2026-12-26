//! `Repetition`: an income or an expense that records itself every month (BAR-43 spec §3.17;
//! BAR-115 plan R1; ADR-0059). Its calendar works on days in the person's time zone, which the
//! store reads, since the database alone knows the zones; nothing here reads a clock.

use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{Currency, Month, UserId, define_id};
use thiserror::Error;
use time::{Date, Duration, OffsetDateTime, PrimitiveDateTime};

use crate::domain::account::AccountId;
use crate::domain::amount::Amount;
use crate::domain::category_choice::CategoryChoice;
use crate::domain::errors::CapitalError;
use crate::domain::note::Note;
use crate::domain::transaction::TransactionDetails;

define_id!(
    /// Identifies a repetition. The server makes it, never the app.
    RepetitionId
);

/// How long after its day begins a repetition records. In Bogotá and the zones west of it the
/// snapshot of the day before is written by then, so the money never counts in a day it is not of.
/// East of it, a day begins while Bogotá's, which the snapshots go by, is still the one before: the
/// money and that day's snapshot fall on the same one, and no figure is wrong either.
const RECORDS_AFTER: Duration = Duration::HOUR;

/// The day of each month a repetition records on, from 1 to 31, as the person chose it: a month
/// that lacks it takes its last one, and the next month that has it takes it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RepetitionDay(u8);

/// The number is no day of a month. It names the rule broken, never the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a repetition's day is from 1 to 31")]
pub struct RepetitionDayError;

impl RepetitionDay {
    pub fn new(day: u8) -> Result<Self, RepetitionDayError> {
        if (1..=31).contains(&day) {
            Ok(Self(day))
        } else {
            Err(RepetitionDayError)
        }
    }

    /// The day of its month that `day` is.
    pub fn of(day: Date) -> Self {
        Self(day.day())
    }

    pub fn get(self) -> u8 {
        self.0
    }

    fn in_month(self, month: Month) -> Date {
        let last = month.last_day();
        last.replace_day(self.0.min(last.day())).unwrap_or(last)
    }

    /// The first of its days that is `today` or later, in `month` or after it.
    fn first_from(self, month: Month, today: Date) -> Date {
        let month = month.max(Month::of(today));
        let day = self.in_month(month);
        if day < today {
            self.in_month(month_after(month))
        } else {
            day
        }
    }
}

/// The month after; the last one of the calendar is its own.
fn month_after(month: Month) -> Month {
    month.last_day().next_day().map_or(month, Month::of)
}

/// What a person says of a repetition, every part of which they may change but the kind, which is
/// its category's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepetitionDetails {
    pub account: AccountId,
    /// In the account's currency.
    pub amount: Amount,
    pub category: CategoryChoice,
    pub note: Option<Note>,
    pub day: RepetitionDay,
}

/// Whether a repetition records. It is read from its account and never stored, so that an archive
/// takes no lock of a repetition (BAR-115 plan R4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RepetitionState {
    Active,
    /// Its account was archived: it records nothing until the person gives it another.
    AccountArchived,
}

impl FixedCode for RepetitionState {
    const ALL: &'static [Self] = &[Self::Active, Self::AccountArchived];

    fn code(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::AccountArchived => "account_archived",
        }
    }
}

/// A repetition, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repetition {
    pub id: RepetitionId,
    pub details: RepetitionDetails,
    /// Its account's.
    pub currency: Currency,
    /// The day it records next, in the person's time zone: the only memory of what it recorded.
    pub next_on: Date,
    pub state: RepetitionState,
}

impl Repetition {
    /// The one that `first`, a transaction recorded by hand, starts. That transaction is its
    /// month's, so the next comes in a later month; and one dated months ago fills none of those
    /// between. `occurred_on` is its day and `today` the day it is, both in the person's zone.
    pub fn started(
        id: RepetitionId,
        first: &TransactionDetails,
        currency: Currency,
        occurred_on: Date,
        today: Date,
    ) -> Self {
        let day = RepetitionDay::of(occurred_on);
        Self {
            id,
            details: RepetitionDetails {
                account: first.account,
                amount: first.amount,
                category: first.category,
                note: first.note.clone(),
                day,
            },
            currency,
            next_on: day.first_from(month_after(Month::of(occurred_on)), today),
            state: RepetitionState::Active,
        }
    }

    /// Whether it is to record when the person's clock says `local`.
    pub fn is_due(&self, local: PrimitiveDateTime) -> bool {
        let from = self.next_on.midnight().saturating_add(RECORDS_AFTER);
        self.state == RepetitionState::Active && from <= local
    }

    /// The transaction of its next day, dated at `day_start`, the start of that day in
    /// the person's zone, however late it is recorded: where midnight happens twice, the one
    /// Postgres gives, the later, as for the start of a month.
    pub fn occurrence(&self, day_start: OffsetDateTime) -> TransactionDetails {
        TransactionDetails {
            account: self.details.account,
            amount: self.details.amount,
            category: self.details.category,
            occurred_at: day_start,
            note: self.details.note.clone(),
        }
    }

    /// The day after `next_on`'s, once that one is recorded: one month on, so that each month missed
    /// is recorded on its own day.
    pub fn following(&self) -> Date {
        let next = month_after(Month::of(self.next_on));
        self.details.day.in_month(next)
    }

    /// The repetition as its person changes it on `today`, in their zone, to an active account of
    /// `currency`. A category of the other kind is refused.
    ///
    /// The same day keeps `next_on`, overdue or not: the months owed are still recorded. A new day
    /// takes the month of `next_on`, which nothing recorded yet, and one that was stopped by its
    /// account starts again from there; either skips the days already gone, so that a change never
    /// records in the past.
    pub fn changed(
        &self,
        to: RepetitionDetails,
        currency: Currency,
        today: Date,
    ) -> Result<Self, CapitalError> {
        if to.category.kind() != self.details.category.kind() {
            return Err(CapitalError::CategoryNotFound);
        }
        let is_kept = to.day == self.details.day && self.state == RepetitionState::Active;
        let next_on = if is_kept {
            self.next_on
        } else {
            to.day.first_from(Month::of(self.next_on), today)
        };
        Ok(Self {
            id: self.id,
            details: to,
            currency,
            next_on,
            state: RepetitionState::Active,
        })
    }
}

/// A repetition whose day has come, with its person, whom the step that records it holds first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DueRepetition {
    pub user: UserId,
    pub id: RepetitionId,
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, ExpenseCategory};
    use rust_decimal::Decimal;
    use time::macros::{date, datetime};

    use super::*;
    use crate::domain::category_choice::DefaultCategory;
    use crate::domain::income_category::IncomeCategory;

    fn day(day: u8) -> RepetitionDay {
        RepetitionDay::new(day).unwrap()
    }

    fn rent() -> TransactionDetails {
        TransactionDetails {
            account: AccountId::generate(),
            amount: Amount::new(Decimal::new(150_000_000, 2)).unwrap(),
            category: CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Other)),
            occurred_at: datetime!(2026-01-05 15:00 UTC),
            note: Some(Note::parse("Arriendo de Ana").unwrap()),
        }
    }

    fn started(occurred_on: Date, today: Date) -> Repetition {
        let id = RepetitionId::generate();
        Repetition::started(id, &rent(), Currency::COP, occurred_on, today)
    }

    /// One of that day that records next on `next_on`.
    fn waiting(chosen: u8, next_on: Date) -> Repetition {
        let mut repetition = started(next_on, next_on);
        repetition.details.day = day(chosen);
        repetition.next_on = next_on;
        repetition
    }

    fn moved(before: &Repetition, chosen: u8, today: Date) -> Date {
        let to = RepetitionDetails {
            day: day(chosen),
            ..before.details.clone()
        };
        before.changed(to, Currency::COP, today).unwrap().next_on
    }

    #[test]
    fn a_day_is_from_1_to_31() {
        for number in [1, 31] {
            assert_eq!(day(number).get(), number);
        }
        for number in [0, 32] {
            assert_eq!(RepetitionDay::new(number), Err(RepetitionDayError));
        }
    }

    #[test]
    fn the_31st_takes_the_last_day_of_a_shorter_month_and_comes_back() {
        for (first, days) in [
            (
                date!(2026 - 12 - 31),
                [
                    date!(2027 - 01 - 31),
                    date!(2027 - 02 - 28),
                    date!(2027 - 03 - 31),
                    date!(2027 - 04 - 30),
                    date!(2027 - 05 - 31),
                ],
            ),
            (
                date!(2027 - 12 - 31),
                [
                    date!(2028 - 01 - 31),
                    date!(2028 - 02 - 29),
                    date!(2028 - 03 - 31),
                    date!(2028 - 04 - 30),
                    date!(2028 - 05 - 31),
                ],
            ),
        ] {
            let mut repetition = started(first, first);
            for expected in days {
                assert_eq!(repetition.next_on, expected);
                repetition.next_on = repetition.following();
            }
            assert_eq!(repetition.details.day, day(31));
        }
    }

    #[test]
    fn the_first_day_is_in_the_first_month_after_whose_day_is_today_or_later() {
        for (occurred_on, today, expected) in [
            // Of today, at the turn of the year too.
            (
                date!(2026 - 06 - 05),
                date!(2026 - 06 - 05),
                date!(2026 - 07 - 05),
            ),
            (
                date!(2026 - 12 - 05),
                date!(2026 - 12 - 05),
                date!(2027 - 01 - 05),
            ),
            // Back-dated within the month: its month is taken though the day is still to come.
            (
                date!(2026 - 06 - 01),
                date!(2026 - 06 - 20),
                date!(2026 - 07 - 01),
            ),
            // Back-dated by months: none between is filled, and today is not too late.
            (
                date!(2026 - 03 - 20),
                date!(2026 - 06 - 19),
                date!(2026 - 06 - 20),
            ),
            (
                date!(2026 - 03 - 20),
                date!(2026 - 06 - 20),
                date!(2026 - 06 - 20),
            ),
            (
                date!(2026 - 03 - 20),
                date!(2026 - 06 - 21),
                date!(2026 - 07 - 20),
            ),
            (
                date!(2025 - 10 - 31),
                date!(2026 - 02 - 28),
                date!(2026 - 02 - 28),
            ),
            (
                date!(2025 - 10 - 30),
                date!(2025 - 12 - 31),
                date!(2026 - 01 - 30),
            ),
        ] {
            let repetition = started(occurred_on, today);
            assert_eq!(repetition.next_on, expected, "{occurred_on} on {today}");
            assert_eq!(repetition.details.day, RepetitionDay::of(occurred_on));
            assert_eq!(repetition.state, RepetitionState::Active);
        }
    }

    #[test]
    fn a_new_day_keeps_the_month_that_is_next_or_takes_the_one_after_once_it_has_passed() {
        for (next_on, chosen, today, expected) in [
            // This month's is recorded: it stays the only one, whatever the day.
            (
                date!(2026 - 07 - 05),
                25,
                date!(2026 - 06 - 10),
                date!(2026 - 07 - 25),
            ),
            (
                date!(2026 - 07 - 05),
                1,
                date!(2026 - 06 - 10),
                date!(2026 - 07 - 01),
            ),
            // This month's is still to come.
            (
                date!(2026 - 06 - 20),
                25,
                date!(2026 - 06 - 10),
                date!(2026 - 06 - 25),
            ),
            (
                date!(2026 - 06 - 20),
                10,
                date!(2026 - 06 - 10),
                date!(2026 - 06 - 10),
            ),
            (
                date!(2026 - 06 - 20),
                9,
                date!(2026 - 06 - 10),
                date!(2026 - 07 - 09),
            ),
            (
                date!(2026 - 12 - 20),
                9,
                date!(2026 - 12 - 10),
                date!(2027 - 01 - 09),
            ),
            (
                date!(2027 - 01 - 30),
                31,
                date!(2027 - 01 - 31),
                date!(2027 - 01 - 31),
            ),
            // Overdue by months: a new day records nothing in the past.
            (
                date!(2026 - 01 - 20),
                15,
                date!(2026 - 03 - 10),
                date!(2026 - 03 - 15),
            ),
            (
                date!(2026 - 01 - 20),
                5,
                date!(2026 - 03 - 10),
                date!(2026 - 04 - 05),
            ),
        ] {
            let before = waiting(RepetitionDay::of(next_on).get(), next_on);
            let after = moved(&before, chosen, today);
            assert_eq!(after, expected, "{next_on} to the {chosen} on {today}");
        }
    }

    #[test]
    fn the_same_day_keeps_the_months_owed_unless_the_account_had_stopped_it() {
        let mut before = waiting(20, date!(2026 - 01 - 20));
        let today = date!(2026 - 03 - 25);
        assert_eq!(moved(&before, 20, today), before.next_on);
        before.state = RepetitionState::AccountArchived;
        assert_eq!(moved(&before, 20, today), date!(2026 - 04 - 20));
        // Archived and given another account before its day came: nothing was missed.
        assert_eq!(moved(&before, 20, date!(2026 - 01 - 10)), before.next_on);
    }

    #[test]
    fn a_change_takes_every_part_but_another_kind() {
        let before = waiting(5, date!(2026 - 07 - 05));
        let to = RepetitionDetails {
            account: AccountId::generate(),
            amount: Amount::new(Decimal::ONE).unwrap(),
            category: CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Dining)),
            note: None,
            day: day(6),
        };
        let today = date!(2026 - 07 - 01);
        let after = before.changed(to.clone(), Currency::USD, today).unwrap();
        assert_eq!((after.id, &after.details), (before.id, &to));
        assert_eq!(after.currency, Currency::USD);

        let income = RepetitionDetails {
            category: CategoryChoice::Default(DefaultCategory::Income(IncomeCategory::Other)),
            ..to
        };
        let refused = before.changed(income, Currency::COP, today).unwrap_err();
        assert_eq!(refused.code(), CapitalError::CATEGORY_NOT_FOUND);
    }

    #[test]
    fn it_is_due_from_01_00_of_its_day_unless_its_account_is_archived() {
        let mut repetition = waiting(5, date!(2026 - 07 - 05));
        for (local, is_due) in [
            (datetime!(2026-07-04 23:59), false),
            (datetime!(2026-07-05 00:59:59.999999), false),
            (datetime!(2026-07-05 01:00), true),
            (datetime!(2026-09-01 00:00), true),
        ] {
            repetition.state = RepetitionState::Active;
            assert_eq!(repetition.is_due(local), is_due, "{local}");
            repetition.state = RepetitionState::AccountArchived;
            assert!(!repetition.is_due(local));
        }
    }

    #[test]
    fn what_it_records_is_the_transaction_that_started_it_on_another_day() {
        let first = rent();
        let on = date!(2026 - 01 - 05);
        let id = RepetitionId::generate();
        let repetition = Repetition::started(id, &first, Currency::COP, on, on);
        let day_start = datetime!(2026-02-05 05:00 UTC);
        let expected = TransactionDetails {
            occurred_at: day_start,
            ..first
        };
        assert_eq!(repetition.occurrence(day_start), expected);
    }

    #[test]
    fn debug_shows_neither_the_amount_nor_the_note() {
        let text = format!("{:?}", waiting(5, date!(2026 - 07 - 05)));
        assert!(!text.contains("Ana") && !text.contains("1500000"), "{text}");
    }

    #[test]
    fn each_state_has_its_code() {
        let codes = RepetitionState::ALL.iter().map(|state| state.code());
        assert_eq!(codes.collect::<Vec<_>>(), ["active", "account_archived"]);
    }

    #[test]
    fn the_calendar_s_last_month_is_followed_by_itself() {
        let last = Month::of(Date::MAX);
        assert_eq!(month_after(last), last);
    }
}
