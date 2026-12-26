//! What repeats every month, against a real Postgres in a container of each test's own: one started
//! with its transaction, once whatever is sent again; the days it records on, through short months,
//! a leap year, the turn of the year, each person's zone and clocks that change at midnight; a run
//! twice, late, and beside another, a stop, a change, an archive and the purge, each made to wait
//! for the other; what a limit or a balance refuses, which stays due; the page of the job; what is
//! another person's found by none; the CHECKs; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use std::future::Future;
use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_postgres::{
    CapitalCategoryRepository, CapitalRepetitionRepository, CapitalTransactionRepository,
    DatabaseUrl, Pools,
};
use barras_capital::application::{RecordRepetitions, RecordedRepetitions};
use barras_capital::domain::account::AccountId;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::category::{CategoryId, NewCategory};
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::claim::{Attempt, Made};
use barras_capital::domain::content;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::name::Name;
use barras_capital::domain::note::Note;
use barras_capital::domain::repetition::{
    DueRepetition, Repetition, RepetitionDay, RepetitionDetails, RepetitionId, RepetitionState,
};
use barras_capital::domain::transaction::{
    MonthInZone, NewTransaction, Transaction, TransactionDetails, TransactionFilter, TransactionId,
};
use barras_capital::domain::transaction_kind::TransactionKind::{self, Expense, Income};
use barras_capital::ports::{
    AccountStore, CategoryStore, RepetitionStep, RepetitionStore, TransactionRecorded,
    TransactionStore,
};
use barras_kernel::{Currency, FixedClock, Month, PageLimit, TimeZone, UserId};
use barras_testkit::closed_port;
use sqlx::PgConnection;
use time::macros::{date, datetime};
use time::{Date, Duration, OffsetDateTime};
use tokio::task::JoinHandle;

use ledger::{Held, Ledger, code, units};

type Step = Result<RepetitionStep, CapitalError>;

/// Noon in Bogotá on the day the tests start most repetitions.
const START: OffsetDateTime = datetime!(2027-01-31 17:00 UTC);

struct Repeating {
    ledger: Ledger,
    transactions: CapitalTransactionRepository,
    categories: CapitalCategoryRepository,
    repetitions: CapitalRepetitionRepository,
}

impl Repeating {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        Self {
            transactions: CapitalTransactionRepository::new(&ledger.pools),
            categories: CapitalCategoryRepository::new(&ledger.pools),
            repetitions: CapitalRepetitionRepository::new(&ledger.pools),
            ledger,
        }
    }

    async fn category(&self, user: UserId, kind: TransactionKind, name: &str) -> CategoryId {
        let new = NewCategory {
            id: CategoryId::generate(),
            kind,
            name: Name::parse(name).unwrap(),
        };
        self.categories.create(user, new, START).await.unwrap().id
    }

    /// Writes the zone with no regard to whether it exists, as one that did when it was saved.
    async fn zone(&self, user: UserId, zone: &str) {
        let statement = format!(
            "INSERT INTO barras.user_settings (user_id, time_zone, created_at, updated_at) \
             SELECT id, '{zone}', now(), now() FROM unnest($1) AS id"
        );
        self.ledger.run(&statement, &[user.as_uuid()]).await;
    }

    async fn try_starting(
        &self,
        user: UserId,
        details: TransactionDetails,
        at: OffsetDateTime,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        let attempt = starting(TransactionId::generate(), details);
        self.transactions.record(user, attempt, at).await
    }

    /// Starts one that is recorded when it happens, and answers the repetition.
    async fn begin(&self, user: UserId, details: TransactionDetails) -> Repetition {
        let at = details.occurred_at;
        self.try_starting(user, details, at).await.unwrap();
        self.list(user).await.pop().unwrap()
    }

    async fn list(&self, user: UserId) -> Vec<Repetition> {
        self.repetitions.list(user).await.unwrap()
    }

    async fn only(&self, user: UserId) -> Repetition {
        let [only] = self.list(user).await.try_into().unwrap();
        only
    }

    /// A run of the job.
    async fn run(&self, at: OffsetDateTime) -> RecordedRepetitions {
        let run = RecordRepetitions {
            repetitions: Arc::new(self.repetitions.clone()),
            clock: Arc::new(FixedClock::new(at)),
        };
        run.execute().await.unwrap()
    }

    async fn transactions_of(&self, user: UserId) -> Vec<Transaction> {
        let filter = TransactionFilter::default();
        self.filtered(user, filter).await
    }

    async fn filtered(&self, user: UserId, filter: TransactionFilter) -> Vec<Transaction> {
        let limit = PageLimit::new(50).unwrap();
        let page = self.transactions.list(user, filter, limit, None).await;
        page.unwrap().items
    }

    /// The times of what the job recorded, the oldest first.
    async fn repeated_at(&self, user: UserId) -> Vec<OffsetDateTime> {
        let mut all = self.transactions_of(user).await;
        all.retain(|kept| kept.is_repeated);
        all.iter()
            .rev()
            .map(|kept| kept.details.occurred_at)
            .collect()
    }

    fn recording(&self, user: UserId, id: RepetitionId, at: OffsetDateTime) -> JoinHandle<Step> {
        let repetitions = self.repetitions.clone();
        let due = DueRepetition { user, id };
        tokio::spawn(async move {
            let transaction = TransactionId::generate();
            repetitions.record_next(due, transaction, at).await
        })
    }

    async fn step(&self, user: UserId, id: RepetitionId, at: OffsetDateTime) -> Step {
        self.recording(user, id, at).await.unwrap()
    }

    /// Lets `first` and then `second` reach what `held` holds, then lets it go.
    async fn meet<A, B>(
        &self,
        held: Held,
        first: impl Future<Output = A> + Send + 'static,
        second: impl Future<Output = B> + Send + 'static,
    ) -> (A, B)
    where
        A: Send + 'static,
        B: Send + 'static,
    {
        let first = tokio::spawn(first);
        self.ledger.waiting_for_a_lock(1).await;
        let second = tokio::spawn(second);
        self.ledger.waiting_for_a_lock(2).await;
        held.release().await;
        (first.await.unwrap(), second.await.unwrap())
    }

    async fn hold(&self, id: RepetitionId) -> Held {
        let statement = "SELECT FROM barras.repetitions WHERE id = ANY($1) FOR UPDATE";
        Held::on(&self.ledger, statement, &[id.as_uuid()]).await
    }

    /// Fills the person's `account` with `count` incomes of 1, skipping the repository and the
    /// balance.
    async fn fill(&self, user: UserId, account: AccountId, count: i32) {
        let statement = format!(
            "INSERT INTO barras.transactions \
                 (id, user_id, account_id, kind, amount, category_code, occurred_at, created_at, \
                  updated_at) \
             SELECT uuidv7(), ids[1], ids[2], 'income', 1, 'other', '2020-01-01', now(), now() \
             FROM (SELECT $1::uuid[] AS ids) AS given, generate_series(1, {count})"
        );
        self.ledger
            .run(&statement, &[user.as_uuid(), account.as_uuid()])
            .await;
    }
}

fn expense(account: AccountId, occurred_at: OffsetDateTime) -> TransactionDetails {
    TransactionDetails {
        account,
        amount: Amount::new(units(10)).unwrap(),
        category: CategoryChoice::Default(DefaultCategory::read(Expense, "housing").unwrap()),
        occurred_at,
        note: Some(Note::parse("Arriendo").unwrap()),
    }
}

/// A try whose person turned «Repetir cada mes» on.
fn starting(
    id: TransactionId,
    details: TransactionDetails,
) -> Attempt<TransactionId, NewTransaction> {
    Attempt {
        id,
        sent: content::of_recording(&details, true),
        judged: Ok(NewTransaction {
            details,
            repetition: Some(RepetitionId::generate()),
        }),
    }
}

fn on_day(repetition: &Repetition, day: u8) -> RepetitionDetails {
    RepetitionDetails {
        day: RepetitionDay::new(day).unwrap(),
        ..repetition.details.clone()
    }
}

fn recorded(transactions: u64) -> RecordedRepetitions {
    RecordedRepetitions {
        transactions,
        passed_over: 0,
    }
}

#[tokio::test]
async fn one_is_started_with_its_transaction_and_a_repeat_makes_no_other() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let account = repeating
        .ledger
        .account_in(user, Currency::USD, 1_000)
        .await;
    let id = TransactionId::generate();
    let details = expense(account, START);

    let first = repeating
        .transactions
        .record(user, starting(id, details.clone()), START)
        .await
        .unwrap();
    let Made::First(first) = first else {
        panic!("a repeat");
    };
    // The repetition it would start has an id of its own at each try.
    let again = repeating
        .transactions
        .record(user, starting(id, details.clone()), START)
        .await
        .unwrap();
    assert_eq!(again, Made::Repeat(first.clone()));

    assert!(!first.transaction.is_repeated);
    let started = repeating.only(user).await;
    let expected = RepetitionDetails {
        account,
        amount: details.amount,
        category: details.category,
        note: details.note.clone(),
        day: RepetitionDay::new(31).unwrap(),
    };
    assert_eq!(started.details, expected);
    assert_eq!(started.currency, Currency::USD);
    assert_eq!(started.next_on, date!(2027 - 02 - 28));
    assert_eq!(started.state, RepetitionState::Active);

    // One made by hand with no repetition starts none, and a second one comes after the first.
    let other = repeating.begin(user, expense(account, START)).await;
    let ids: Vec<RepetitionId> = repeating
        .list(user)
        .await
        .iter()
        .map(|one| one.id)
        .collect();
    assert_eq!(ids, [started.id, other.id]);
    repeating.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn each_month_missed_is_recorded_on_its_day_through_short_months_and_a_leap_year() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 1_000).await;
    repeating.begin(user, expense(account, START)).await;

    // 14 months later, on 31 March 2028 at 01:00 in Bogotá.
    let late = datetime!(2028-03-31 06:00 UTC);
    assert_eq!(repeating.run(late).await, recorded(14));
    assert_eq!(repeating.run(late).await, recorded(0));

    let days = [
        date!(2027 - 02 - 28),
        date!(2027 - 03 - 31),
        date!(2027 - 04 - 30),
        date!(2027 - 05 - 31),
        date!(2027 - 06 - 30),
        date!(2027 - 07 - 31),
        date!(2027 - 08 - 31),
        date!(2027 - 09 - 30),
        date!(2027 - 10 - 31),
        date!(2027 - 11 - 30),
        date!(2027 - 12 - 31),
        date!(2028 - 01 - 31),
        date!(2028 - 02 - 29),
        date!(2028 - 03 - 31),
    ];
    let midnights = days.map(|day: Date| day.midnight().assume_utc() + Duration::hours(5));
    assert_eq!(repeating.repeated_at(user).await, midnights);
    assert_eq!(repeating.only(user).await.next_on, date!(2028 - 04 - 30));
    assert_eq!(repeating.ledger.balance(account).await, units(850));
    repeating.ledger.assert_adds_up().await;

    // What it records says what the repetition does, and is its person's to edit and delete.
    let newest = repeating.transactions_of(user).await.remove(0);
    let expected = expense(account, midnights[13]);
    assert_eq!(newest.details, expected);
    let edited = TransactionDetails {
        amount: Amount::new(units(20)).unwrap(),
        ..expected
    };
    let answer = repeating
        .transactions
        .edit(user, newest.id, edited, late)
        .await;
    assert!(answer.unwrap().transaction.is_repeated);
}

#[tokio::test]
async fn it_records_from_one_in_the_morning_of_each_person_s_zone() {
    let repeating = Repeating::start().await;
    // The last has a name no release of the zones holds: the default one, and no harm to others.
    for (zone, starts, one_o_clock) in [
        (
            None,
            datetime!(2027-02-28 05:00 UTC),
            datetime!(2027-02-28 06:00 UTC),
        ),
        (
            Some("Asia/Tokyo"),
            datetime!(2027-02-27 15:00 UTC),
            datetime!(2027-02-27 16:00 UTC),
        ),
        (
            Some("Pacific/Kiritimati"),
            datetime!(2027-02-27 10:00 UTC),
            datetime!(2027-02-27 11:00 UTC),
        ),
        (
            Some("Nowhere/Land"),
            datetime!(2027-02-28 05:00 UTC),
            datetime!(2027-02-28 06:00 UTC),
        ),
    ] {
        let user = repeating.ledger.user().await;
        let account = repeating.ledger.account(user, 100).await;
        if let Some(zone) = zone {
            repeating.zone(user, zone).await;
        }
        // Started on the first instant of 31 January in the person's zone.
        let started = repeating
            .begin(user, expense(account, starts - Duration::days(28)))
            .await;
        let repeated = RepetitionDetails {
            day: RepetitionDay::new(31).unwrap(),
            ..started.details
        };
        let at = starts - Duration::days(20);
        let changed = repeating
            .repetitions
            .change(user, started.id, repeated, at)
            .await;
        assert_eq!(changed.unwrap().next_on, date!(2027 - 02 - 28), "{zone:?}");

        let early = one_o_clock - Duration::MICROSECOND;
        let due = |at| repeating.repetitions.due(at, None);
        let is_due = |page: &[DueRepetition]| page.iter().any(|due| due.id == started.id);
        assert!(!is_due(&due(early).await.unwrap()), "{zone:?}");
        let step = repeating.step(user, started.id, early).await.unwrap();
        assert_eq!(step, RepetitionStep::NotDue, "{zone:?}");
        assert!(is_due(&due(one_o_clock).await.unwrap()), "{zone:?}");
        let step = repeating.step(user, started.id, one_o_clock).await.unwrap();
        assert_eq!(step, RepetitionStep::Recorded, "{zone:?}");
        assert_eq!(repeating.repeated_at(user).await, [starts], "{zone:?}");
    }
}

#[tokio::test]
async fn a_zone_changed_moves_the_hour_and_never_the_day() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 100).await;
    let id = repeating.begin(user, expense(account, START)).await.id;
    let at = datetime!(2027-02-28 06:00 UTC);
    assert_eq!(repeating.run(at).await, recorded(1));

    repeating.zone(user, "Asia/Tokyo").await;
    assert_eq!(repeating.run(at).await, recorded(0));
    let at = datetime!(2027-03-30 16:00 UTC);
    let early = repeating.step(user, id, at - Duration::SECOND).await;
    assert_eq!(early.unwrap(), RepetitionStep::NotDue);
    assert_eq!(repeating.run(at).await, recorded(1));

    let midnights = [
        datetime!(2027-02-28 05:00 UTC),
        datetime!(2027-03-30 15:00 UTC),
    ];
    assert_eq!(repeating.repeated_at(user).await, midnights);
    assert_eq!(repeating.only(user).await.next_on, date!(2027 - 04 - 30));
}

// The rule that spares the job from a name Postgres dropped must take every one it has.
#[tokio::test]
async fn every_zone_a_person_may_save_is_one_the_job_reads() {
    let ledger = Ledger::start().await;
    let refused: (i64, i64) = sqlx::query_as(
        "SELECT count(*), \
                count(*) FILTER (WHERE NOT pg_input_is_valid('2000-01-01 00:00 ' || name, \
                                                             'timestamptz')) \
         FROM pg_timezone_names",
    )
    .fetch_one(&mut ledger.connect().await)
    .await
    .unwrap();
    assert!(refused.0 > 400, "{refused:?}");
    assert_eq!(refused.1, 0);
}

#[tokio::test]
async fn a_day_whose_clocks_change_at_midnight_is_recorded_on_that_day_and_in_its_month() {
    let repeating = Repeating::start().await;
    // Santiago skips the first hour of the day. Havana has two first hours, on the 7th and, in
    // 2026, on the 1st, where an instant of the month before would count in that month.
    for (zone, day, start) in [
        (
            "America/Santiago",
            date!(2026 - 09 - 06),
            datetime!(2026-09-06 04:00 UTC),
        ),
        (
            "America/Havana",
            date!(2026 - 11 - 01),
            datetime!(2026-11-01 04:00 UTC),
        ),
        (
            "America/Havana",
            date!(2027 - 11 - 07),
            datetime!(2027-11-07 05:00 UTC),
        ),
    ] {
        let user = repeating.ledger.user().await;
        let account = repeating.ledger.account(user, 100).await;
        repeating.zone(user, zone).await;
        let noon = start + Duration::hours(12);
        let started = repeating
            .begin(user, expense(account, noon - Duration::days(31)))
            .await;
        let to = on_day(&started, day.day());
        let at = noon - Duration::days(25);
        let changed = repeating.repetitions.change(user, started.id, to, at).await;
        assert_eq!(changed.unwrap().next_on, day, "{zone}");

        let step = repeating.step(user, started.id, noon).await.unwrap();
        assert_eq!(step, RepetitionStep::Recorded, "{zone}");
        assert_eq!(repeating.repeated_at(user).await, [start], "{zone}");
        let month = MonthInZone {
            month: Month::of(day),
            zone: TimeZone::parse(zone).unwrap(),
        };
        let filter = TransactionFilter {
            month: Some(month),
            ..TransactionFilter::default()
        };
        let of_the_month = repeating.filtered(user, filter).await;
        assert!(of_the_month.iter().any(|kept| kept.is_repeated), "{zone}");
        let local: Date = sqlx::query_scalar("SELECT ($1 AT TIME ZONE $2)::date")
            .bind(start)
            .bind(zone)
            .fetch_one(&mut repeating.ledger.connect().await)
            .await
            .unwrap();
        assert_eq!(local, day, "{zone}");
    }
}

#[tokio::test]
async fn what_this_month_recorded_and_its_person_deleted_does_not_come_back() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 100).await;
    repeating.begin(user, expense(account, START)).await;
    let at = datetime!(2027-02-28 12:00 UTC);
    assert_eq!(repeating.run(at).await, recorded(1));
    let id = repeating.transactions_of(user).await[0].id;

    repeating.transactions.delete(user, id, at).await.unwrap();

    assert_eq!(repeating.run(at).await, recorded(0));
    assert!(repeating.repeated_at(user).await.is_empty());
    assert_eq!(repeating.ledger.balance(account).await, units(90));
    // Its id stays spent, though the job claimed none.
    let again = repeating
        .transactions
        .record(user, starting(id, expense(account, at)), at)
        .await;
    assert_eq!(code(&again), Some("RECORD_DELETED"));
    repeating.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn two_steps_at_once_record_the_month_once() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 100).await;
    let id = repeating.begin(user, expense(account, START)).await.id;
    let at = datetime!(2027-02-28 12:00 UTC);

    let held = repeating.hold(id).await;
    let one = repeating.recording(user, id, at);
    let two = repeating.recording(user, id, at);
    repeating.ledger.waiting_for_a_lock(2).await;
    held.release().await;

    let mut steps = [one.await.unwrap().unwrap(), two.await.unwrap().unwrap()];
    steps.sort_by_key(|step| *step == RepetitionStep::NotDue);
    assert_eq!(steps, [RepetitionStep::Recorded, RepetitionStep::NotDue]);
    assert_eq!(repeating.repeated_at(user).await.len(), 1);
    assert_eq!(repeating.only(user).await.next_on, date!(2027 - 03 - 31));
    repeating.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_step_beside_a_stop_or_a_change_goes_before_it_or_finds_what_it_left() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 1_000).await;
    let at = datetime!(2027-02-28 12:00 UTC);
    for step_first in [true, false] {
        let id = repeating.begin(user, expense(account, START)).await.id;
        let store = repeating.repetitions.clone();
        let stop = async move { store.stop(user, id).await };
        let store = repeating.repetitions.clone();
        let transaction = TransactionId::generate();
        let due = DueRepetition { user, id };
        let step = async move { store.record_next(due, transaction, at).await };
        let held = repeating.hold(id).await;
        let (step, stop) = if step_first {
            repeating.meet(held, step, stop).await
        } else {
            let (stop, step) = repeating.meet(held, stop, step).await;
            (step, stop)
        };
        assert_eq!(code(&stop), None);
        let expected = if step_first {
            RepetitionStep::Recorded
        } else {
            RepetitionStep::NotDue
        };
        assert_eq!(step.unwrap(), expected);
        assert_eq!(repeating.list(user).await, []);
    }
    // What the first of them recorded stays.
    assert_eq!(repeating.repeated_at(user).await.len(), 1);

    for step_first in [true, false] {
        let started = repeating.begin(user, expense(account, START)).await;
        let id = started.id;
        // The 15th is gone in February, whether this month's was recorded or not.
        let to = on_day(&started, 15);
        let store = repeating.repetitions.clone();
        let change = async move { store.change(user, id, to, at).await };
        let store = repeating.repetitions.clone();
        let transaction = TransactionId::generate();
        let due = DueRepetition { user, id };
        let step = async move { store.record_next(due, transaction, at).await };
        let held = repeating.hold(id).await;
        let (step, change) = if step_first {
            repeating.meet(held, step, change).await
        } else {
            let (change, step) = repeating.meet(held, change, step).await;
            (step, change)
        };
        let expected = if step_first {
            RepetitionStep::Recorded
        } else {
            RepetitionStep::NotDue
        };
        assert_eq!(step.unwrap(), expected);
        assert_eq!(change.unwrap().next_on, date!(2027 - 03 - 15));
        repeating.repetitions.stop(user, id).await.unwrap();
    }
    repeating.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_step_beside_the_archive_of_its_account_is_in_it_or_records_nothing() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let at = datetime!(2027-02-28 12:00 UTC);
    for step_first in [true, false] {
        // 10 leave it empty, as an archive asks.
        let account = repeating.ledger.account(user, 10).await;
        let id = repeating.begin(user, expense(account, START)).await.id;
        let accounts = repeating.ledger.accounts.clone();
        let archive = async move { accounts.archive(user, account, at).await };
        let store = repeating.repetitions.clone();
        let transaction = TransactionId::generate();
        let due = DueRepetition { user, id };
        let step = async move { store.record_next(due, transaction, at).await };
        let held = Held::accounts(&repeating.ledger, &[account]).await;
        let (step, archive) = if step_first {
            repeating.meet(held, step, archive).await
        } else {
            let (archive, step) = repeating.meet(held, archive, step).await;
            (step, archive)
        };
        let step = step.unwrap();
        let listed = repeating.list(user).await.pop().unwrap();
        if step_first {
            assert_eq!(step, RepetitionStep::Recorded);
            assert_eq!(code(&archive), Some("ACCOUNT_NOT_EMPTY"));
            assert_eq!(listed.state, RepetitionState::Active);
        } else {
            assert_eq!((step, code(&archive)), (RepetitionStep::NotDue, None));
            assert_eq!(listed.state, RepetitionState::AccountArchived);
            assert_eq!(listed.next_on, date!(2027 - 02 - 28));
            assert_eq!(repeating.repetitions.due(at, None).await.unwrap(), []);
        }
    }
    repeating.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn a_step_beside_the_purge_of_its_person_never_waits_in_a_circle() {
    let repeating = Repeating::start().await;
    let at = datetime!(2027-02-28 12:00 UTC);

    // The purge first: the step passes over the person at once, and a change and a stop wait with
    // nothing of theirs, then find nothing.
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 100).await;
    let started = repeating.begin(user, expense(account, START)).await;
    let purge = Held::person(&repeating.ledger, user).await;
    let step = repeating.step(user, started.id, at).await;
    assert_eq!(step.unwrap(), RepetitionStep::NotDue);
    let (store, id, to) = (repeating.repetitions.clone(), started.id, started.details);
    let change = tokio::spawn(async move { store.change(user, id, to, at).await });
    let store = repeating.repetitions.clone();
    let stop = tokio::spawn(async move { store.stop(user, id).await });
    repeating.ledger.waiting_for_a_lock(2).await;
    purge.purge(user, &["repetitions", "accounts"]).await;
    let found = [code(&change.await.unwrap()), code(&stop.await.unwrap())];
    assert_eq!(found, [Some("REPETITION_NOT_FOUND"); 2]);

    // The step first: the purge waits for the person, then takes what it recorded too.
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 100).await;
    let id = repeating.begin(user, expense(account, START)).await.id;
    let held = Held::accounts(&repeating.ledger, &[account]).await;
    let store = repeating.repetitions.clone();
    let due = DueRepetition { user, id };
    let step = async move { store.record_next(due, TransactionId::generate(), at).await };
    let mut purging = repeating.ledger.connect().await;
    let purge = async move { delete_person(&mut purging, user).await };
    let (step, deleted) = repeating.meet(held, step, purge).await;
    assert_eq!(step.unwrap(), RepetitionStep::Recorded);
    assert_eq!(deleted, 1);
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM barras.repetitions) \
              + (SELECT count(*) FROM barras.transactions)",
    )
    .fetch_one(&mut repeating.ledger.connect().await)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

async fn delete_person(connection: &mut PgConnection, user: UserId) -> u64 {
    sqlx::query("DELETE FROM barras.users WHERE id = $1")
        .bind(user.as_uuid())
        .execute(connection)
        .await
        .unwrap()
        .rows_affected()
}

#[tokio::test]
async fn one_whose_person_is_at_a_limit_stays_due_beside_one_who_is_not() {
    let repeating = Repeating::start().await;
    let at = datetime!(2027-02-28 12:00 UTC);
    let mut people = Vec::new();
    for _ in 0..4 {
        let user = repeating.ledger.user().await;
        let account = repeating.ledger.account(user, 100).await;
        let id = repeating.begin(user, expense(account, START)).await.id;
        people.push((user, account, id));
    }
    let [full, spent, drained, free] = people.try_into().unwrap();
    repeating.fill(full.0, full.1, 99_999).await;
    // As many records deleted as may guard their ids at once, which the job counts and never clears.
    repeating
        .ledger
        .run(
            "INSERT INTO barras.record_claims (id, user_id, kind, deleted_at) \
             SELECT uuidv7(), user_id, 'transaction', '2027-02-20' \
             FROM unnest($1) AS user_id, generate_series(1, 100000)",
            &[spent.0.as_uuid()],
        )
        .await;
    repeating
        .ledger
        .run(
            "UPDATE barras.accounts SET balance = -999999999999999999.99, \
                 opening_balance = -999999999999999989.99 WHERE id = ANY($1)",
            &[drained.1.as_uuid()],
        )
        .await;

    for (person, refusal) in [
        (full, "TRANSACTION_LIMIT_REACHED"),
        (spent, "TRANSACTION_LIMIT_REACHED"),
        (drained, "BALANCE_OUT_OF_RANGE"),
    ] {
        let (user, account, id) = person;
        let before = repeating.ledger.balances(account).await;
        let step = repeating.step(user, id, at).await;
        assert_eq!(code(&step), Some(refusal));
        assert_eq!(repeating.ledger.balances(account).await, before);
        assert!(repeating.repeated_at(user).await.is_empty());
        assert_eq!(repeating.only(user).await.next_on, date!(2027 - 02 - 28));
    }
    let run = repeating.run(at).await;
    assert_eq!((run.transactions, run.passed_over), (1, 3));
    assert_eq!(repeating.repeated_at(free.0).await.len(), 1);

    // It is recorded once its person makes room.
    let id = repeating.transactions_of(full.0).await[0].id;
    repeating.transactions.delete(full.0, id, at).await.unwrap();
    let run = repeating.run(at).await;
    assert_eq!((run.transactions, run.passed_over), (1, 2));
}

#[tokio::test]
async fn two_started_at_once_at_49_leave_50_and_the_refused_one_nothing() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let (one, two) = (
        repeating.ledger.account(user, 100).await,
        repeating.ledger.account(user, 100).await,
    );
    for _ in 0..49 {
        let details = expense(one, START);
        repeating.try_starting(user, details, START).await.unwrap();
    }
    // Neither waits for the other's account: they meet at the count.
    let ids = [TransactionId::generate(), TransactionId::generate()];
    let [first, second] = [(ids[0], one), (ids[1], two)].map(|(id, account)| {
        let transactions = repeating.transactions.clone();
        async move {
            let attempt = starting(id, expense(account, START));
            transactions.record(user, attempt, START).await
        }
    });
    let held = Held::accounts(&repeating.ledger, &[one, two]).await;
    let (first, second) = repeating.meet(held, first, second).await;

    let mut codes = [code(&first), code(&second)];
    codes.sort_unstable();
    assert_eq!(codes, [None, Some("REPETITION_LIMIT_REACHED")]);
    assert_eq!(repeating.list(user).await.len(), 50);
    assert_eq!(repeating.transactions_of(user).await.len(), 50);
    repeating.ledger.assert_adds_up().await;

    // One of an archived account counts, and the refused try left no claim: its id is good once
    // there is room.
    let (refused, account) = if first.is_err() {
        (ids[0], one)
    } else {
        (ids[1], two)
    };
    let stopped = repeating.list(user).await[0].id;
    repeating.repetitions.stop(user, stopped).await.unwrap();
    let attempt = starting(refused, expense(account, START));
    let made = repeating.transactions.record(user, attempt, START).await;
    assert!(matches!(made, Ok(Made::First(_))));
}

#[tokio::test]
async fn a_change_takes_what_a_record_would_and_keeps_an_archived_category_it_had() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 100).await;
    let pets = repeating.category(user, Expense, "Mascotas").await;
    let gone = repeating.category(user, Expense, "Vieja").await;
    let wages = repeating.category(user, Income, "Sueldo").await;
    let own = |id, kind| CategoryChoice::Own { id, kind };
    let details = TransactionDetails {
        category: own(pets, Expense),
        ..expense(account, START)
    };
    let started = repeating.begin(user, details.clone()).await;
    for category in [pets, gone] {
        repeating
            .categories
            .archive(user, category, START)
            .await
            .unwrap();
    }

    // By hand it takes no archived one, and the job does.
    let by_hand = repeating.try_starting(user, details, START).await;
    assert_eq!(code(&by_hand), Some("CATEGORY_NOT_FOUND"));
    let at = datetime!(2027-02-28 12:00 UTC);
    assert_eq!(repeating.run(at).await, recorded(1));

    let change = |details| repeating.repetitions.change(user, started.id, details, at);
    let salary = CategoryChoice::Default(DefaultCategory::read(Income, "salary").unwrap());
    for category in [own(gone, Expense), own(wages, Income), salary] {
        let to = RepetitionDetails {
            category,
            ..started.details.clone()
        };
        assert_eq!(code(&change(to).await), Some("CATEGORY_NOT_FOUND"));
    }
    let dollars = repeating.ledger.account_in(user, Currency::USD, 100).await;
    let to = RepetitionDetails {
        account: dollars,
        amount: Amount::new(units(25)).unwrap(),
        note: None,
        ..started.details.clone()
    };
    let changed = change(to.clone()).await.unwrap();
    assert_eq!((&changed.details, &changed.currency), (&to, &Currency::USD));
    assert_eq!(changed.next_on, date!(2027 - 03 - 31));
    assert_eq!(repeating.only(user).await, changed);
    let run = repeating.run(datetime!(2027-03-31 12:00 UTC)).await;
    assert_eq!(run, recorded(1));
    assert_eq!(repeating.ledger.balance(dollars).await, units(75));
    repeating.ledger.assert_adds_up().await;
}

#[tokio::test]
async fn an_account_archived_stops_it_until_a_change_gives_it_another() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 10).await;
    let other = repeating.ledger.account(user, 100).await;
    let started = repeating.begin(user, expense(account, START)).await;
    repeating
        .ledger
        .accounts
        .archive(user, account, START)
        .await
        .unwrap();

    // Four months later, and none of them is filled.
    let at = datetime!(2027-06-10 12:00 UTC);
    assert_eq!(repeating.run(at).await, recorded(0));
    assert_eq!(
        repeating.only(user).await.state,
        RepetitionState::AccountArchived
    );
    let same = started.details.clone();
    let refused = repeating
        .repetitions
        .change(user, started.id, same, at)
        .await;
    assert_eq!(code(&refused), Some("ACCOUNT_NOT_FOUND"));
    let to = RepetitionDetails {
        account: other,
        ..started.details
    };
    let changed = repeating
        .repetitions
        .change(user, started.id, to, at)
        .await
        .unwrap();
    assert_eq!(changed.state, RepetitionState::Active);
    assert_eq!(changed.next_on, date!(2027 - 06 - 30));
    assert_eq!(repeating.run(at).await, recorded(0));
}

#[tokio::test]
async fn what_is_another_person_s_is_found_by_none_and_changes_nothing() {
    let repeating = Repeating::start().await;
    let (user, other) = (repeating.ledger.user().await, repeating.ledger.user().await);
    let mine = repeating.ledger.account(user, 100).await;
    let theirs = repeating.ledger.account(other, 100).await;
    let their_pets = repeating.category(other, Expense, "Mascotas").await;
    let started = repeating.begin(user, expense(mine, START)).await;
    let id = started.id;
    let at = datetime!(2027-02-28 12:00 UTC);

    let store = &repeating.repetitions;
    assert_eq!(repeating.list(other).await, []);
    let to = RepetitionDetails {
        account: theirs,
        ..started.details.clone()
    };
    let changed = store.change(other, id, to.clone(), at).await;
    assert_eq!(code(&changed), Some("REPETITION_NOT_FOUND"));
    let stopped = store.stop(other, id).await;
    assert_eq!(code(&stopped), Some("REPETITION_NOT_FOUND"));
    let step = repeating.step(other, id, at).await.unwrap();
    assert_eq!(step, RepetitionStep::NotDue);

    let changed = store.change(user, id, to, at).await;
    assert_eq!(code(&changed), Some("ACCOUNT_NOT_FOUND"));
    let category = CategoryChoice::Own {
        id: their_pets,
        kind: Expense,
    };
    let to = RepetitionDetails {
        category,
        ..started.details.clone()
    };
    let changed = store.change(user, id, to, at).await;
    assert_eq!(code(&changed), Some("CATEGORY_NOT_FOUND"));
    assert_eq!(repeating.only(user).await, started);
    assert_eq!(repeating.ledger.balance(theirs).await, units(100));
}

#[tokio::test]
async fn the_job_reads_what_is_due_a_page_at_a_time_by_the_index_of_its_day() {
    let repeating = Repeating::start().await;
    let user = repeating.ledger.user().await;
    let account = repeating.ledger.account(user, 100).await;
    // 1,001 due among 60,000 that are not, as on any day but the first of a month.
    let mut connection = repeating.ledger.connect().await;
    sqlx::query(
        "INSERT INTO barras.repetitions \
             (id, user_id, account_id, kind, amount, category_code, day, next_on, created_at, \
              updated_at) \
         SELECT uuidv7(), $1, $2, 'expense', 1, 'other', 1, \
                CASE WHEN n % 61 = 0 THEN date '2027-02-01' ELSE date '2027-03-01' END, \
                now(), now() \
         FROM generate_series(1, 61061) AS n",
    )
    .bind(user.as_uuid())
    .bind(account.as_uuid())
    .execute(&mut connection)
    .await
    .unwrap();
    sqlx::raw_sql("VACUUM (ANALYZE) barras.repetitions")
        .execute(&mut connection)
        .await
        .unwrap();

    let at = datetime!(2027-02-20 12:00 UTC);
    let first = repeating.repetitions.due(at, None).await.unwrap();
    let after = first.last().map(|due| due.id);
    let second = repeating.repetitions.due(at, after).await.unwrap();
    let last = second.last().map(|due| due.id);
    let none = repeating.repetitions.due(at, last).await.unwrap();

    assert_eq!([first.len(), second.len(), none.len()], [1_000, 1, 0]);
    let mut ids: Vec<RepetitionId> = first.iter().chain(&second).map(|due| due.id).collect();
    assert!(ids.is_sorted());
    ids.dedup();
    assert_eq!(ids.len(), 1_001);
    // Each session tells what it scanned when it ends, so the store's own statement is what is
    // counted, and no copy of it.
    repeating.ledger.pools.close().await;
    let mut scans: i64 = 0;
    for _ in 0..500 {
        scans = sqlx::query_scalar(
            "SELECT idx_scan FROM pg_stat_user_indexes \
             WHERE indexrelname = 'repetitions_next_on_idx'",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        if scans >= 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(scans >= 1, "the index of the day was never read");
}

#[tokio::test]
async fn the_table_takes_what_the_domain_does_and_nothing_else() {
    let repeating = Repeating::start().await;
    let (user, other) = (repeating.ledger.user().await, repeating.ledger.user().await);
    let account = repeating.ledger.account(user, 0).await;
    let theirs = repeating.ledger.account(other, 0).await;
    let their_pets = repeating.category(other, Expense, "Mascotas").await;
    let insert = async |column: &str, value: &str| {
        let account = format!("'{}'", account.as_uuid());
        let mut values = [
            ("account_id", account.as_str()),
            ("kind", "'expense'"),
            ("amount", "1"),
            ("category_code", "'other'"),
            ("category_id", "NULL"),
            ("note", "NULL"),
            ("day", "31"),
            ("next_on", "'2027-02-28'"),
        ];
        for one in &mut values {
            if one.0 == column {
                one.1 = value;
            }
        }
        let values = values.map(|(_, value)| value).join(", ");
        let statement = format!(
            "INSERT INTO barras.repetitions \
                 (id, user_id, account_id, kind, amount, category_code, category_id, note, day, \
                  next_on, created_at, updated_at) \
             VALUES (uuidv7(), '{}', {values}, now(), now())",
            user.as_uuid()
        );
        repeating.ledger.refusal(statement).await
    };

    for (column, value) in [
        ("kind", "'income'"),
        ("category_code", "'housing'"),
        ("note", "repeat('ñ', 200)"),
        ("day", "1"),
    ] {
        assert_eq!(insert(column, value).await, None, "{column} {value}");
    }
    for (column, value, constraint) in [
        ("kind", "'transfer'", "category_code_fits_kind_check"),
        ("amount", "0", "amount_check"),
        ("amount", "'NaN'", "amount_check"),
        ("category_code", "NULL", "one_category_check"),
        ("category_id", "uuidv7()", "one_category_check"),
        ("category_code", "'salary'", "category_code_fits_kind_check"),
        ("note", "''", "note_check"),
        ("note", "' a'", "note_check"),
        ("note", "E'a\\nb'", "note_check"),
        ("note", "repeat('ñ', 201)", "note_check"),
        ("day", "0", "day_check"),
        ("day", "32", "day_check"),
        ("next_on", "'1899-12-31'", "next_on_check"),
        ("next_on", "'infinity'", "next_on_check"),
    ] {
        let expected = ("23514".to_owned(), format!("repetitions_{constraint}"));
        let refused = insert(column, value).await;
        assert_eq!(refused, Some(expected), "{column} {value}");
    }
    let theirs = format!("'{}'", theirs.as_uuid());
    assert_eq!(insert("account_id", &theirs).await.unwrap().0, "23503");
    let statement = format!(
        "UPDATE barras.repetitions SET category_code = NULL, category_id = '{}'",
        their_pets.as_uuid()
    );
    let refused = repeating.ledger.refusal(statement).await;
    assert_eq!(refused.unwrap().0, "23503");
}

#[tokio::test]
async fn a_database_that_does_not_answer_is_the_code_of_an_outage() {
    let url = format!(
        "postgres://barras:barras@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("barras-ingest", &url, &url, NonZeroU32::new(5).unwrap());
    let store = CapitalRepetitionRepository::new(&pools);
    let (user, id) = (UserId::generate(), RepetitionId::generate());
    let details = expense(AccountId::generate(), START);
    let to = RepetitionDetails {
        account: details.account,
        amount: details.amount,
        category: details.category,
        note: None,
        day: RepetitionDay::new(1).unwrap(),
    };
    let due = DueRepetition { user, id };

    let (list, change, stop, page, step) = tokio::join!(
        store.list(user),
        store.change(user, id, to, START),
        store.stop(user, id),
        store.due(START, None),
        store.record_next(due, TransactionId::generate(), START),
    );

    let codes = [
        code(&list),
        code(&change),
        code(&stop),
        code(&page),
        code(&step),
    ];
    assert_eq!(codes, [Some("CAPITAL_UNAVAILABLE"); 5]);
}
