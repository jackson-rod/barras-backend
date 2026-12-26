//! `RecordRepetitions`: what people asked to repeat is recorded on its day, without asking again
//! (BAR-43 spec §3.17; BAR-115 plan R5 to R8; ADR-0059).

use std::collections::HashSet;
use std::sync::Arc;

use barras_kernel::{Clock, UserId};
use time::OffsetDateTime;

use crate::domain::errors::CapitalError;
use crate::domain::repetition::DueRepetition;
use crate::domain::transaction::TransactionId;
use crate::ports::{RepetitionStep, RepetitionStore};

/// What a run did. It names no one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecordedRepetitions {
    /// The transactions it recorded, one for each month of a repetition.
    pub transactions: u64,
    /// The repetitions that a limit or a balance out of range refused. They stay due.
    pub passed_over: u64,
}

/// How many steps may fail one after another before the run ends: by then it is the store that is
/// down, and not one row that cannot be recorded.
const FAILURES_IN_A_ROW: u32 = 5;

/// Records every month that is due of everyone's repetitions, page by page until none is left. Each
/// is a step of its own, so what was recorded is kept whatever becomes of the rest, and a run after
/// this one, or beside it, records only what is still due.
///
/// One whose step fails holds no one back: the run goes on and ends with the first of those errors,
/// so that it is tried again. It ends at once after `FAILURES_IN_A_ROW`, or when the store cannot say
/// which are due.
pub struct RecordRepetitions {
    pub repetitions: Arc<dyn RepetitionStore>,
    pub clock: Arc<dyn Clock>,
}

/// What a run has come to so far.
#[derive(Default)]
struct Progress {
    done: RecordedRepetitions,
    /// Who is at the limit of transactions, whose others need no step to say so: each would count
    /// all of theirs again. It holds an id for each such person alone, and they are few.
    full: HashSet<UserId>,
    first_error: Option<CapitalError>,
    failures_in_a_row: u32,
}

impl RecordRepetitions {
    pub async fn execute(&self) -> Result<RecordedRepetitions, CapitalError> {
        let now = self.clock.now();
        let mut run = Progress::default();
        let mut after = None;
        loop {
            // By id, never from the start: one that is passed over stays due, and would come again.
            let page = self.repetitions.due(now, after).await?;
            let Some(last) = page.last() else {
                return run.first_error.map_or(Ok(run.done), Err);
            };
            after = Some(last.id);
            for due in page {
                if run.full.contains(&due.user) {
                    run.done.passed_over += 1;
                    continue;
                }
                let caught_up = self.catch_up(due, now, &mut run).await;
                run.note(due.user, caught_up)?;
            }
        }
    }

    /// Records the repetition's months that are due, the oldest first, one a step.
    async fn catch_up(
        &self,
        due: DueRepetition,
        now: OffsetDateTime,
        run: &mut Progress,
    ) -> Result<(), CapitalError> {
        loop {
            let id = TransactionId::generate();
            match self.repetitions.record_next(due, id, now).await? {
                RepetitionStep::Recorded => {
                    run.done.transactions += 1;
                    run.failures_in_a_row = 0;
                }
                RepetitionStep::NotDue => return Ok(()),
            }
        }
    }
}

impl Progress {
    /// Takes in how one of `user`'s ended, and answers the error that ends the run, if it does.
    fn note(
        &mut self,
        user: UserId,
        caught_up: Result<(), CapitalError>,
    ) -> Result<(), CapitalError> {
        match caught_up {
            Ok(()) => {}
            // Only their person can make room, so the others do not wait for them.
            Err(CapitalError::TransactionLimitReached) => {
                self.full.insert(user);
                self.done.passed_over += 1;
            }
            // Of this one alone: an expense may fit where an income does not.
            Err(CapitalError::BalanceOutOfRange) => self.done.passed_over += 1,
            Err(error) => {
                self.failures_in_a_row += 1;
                let first = self.first_error.take().unwrap_or(error);
                if self.failures_in_a_row == FAILURES_IN_A_ROW {
                    return Err(first);
                }
                self.first_error = Some(first);
                return Ok(());
            }
        }
        self.failures_in_a_row = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use barras_kernel::TimeZone;
    use time::macros::datetime;
    use time::{Duration, UtcOffset};

    use super::*;
    use crate::application::tests::{
        accounts_of, add, ago, assert_code, assert_unavailable, balance, bank, category, close,
        expense, income, open, own, repeated, repeating, repetitions_of, retire, spend,
        transactions_of,
    };
    use crate::application::{DeleteTransactionInput, EditTransactionInput};
    use crate::domain::balance::Balance;
    use crate::domain::limits::TRANSACTION_LIMIT;
    use crate::domain::note::Note;
    use crate::domain::repetition::{Repetition, RepetitionDetails, RepetitionId};
    use crate::domain::transaction::{Transaction, TransactionDetails};
    use crate::domain::transaction_kind::TransactionKind::Expense;
    use crate::testing::Fakes;

    /// Moves the fakes' clock on to `at`.
    fn wait_until(fakes: &Fakes, at: OffsetDateTime) {
        fakes.clock.advance(at - fakes.clock.now());
    }

    /// The instants of what was repeated of the person's, oldest first.
    async fn repeated_at(fakes: &Fakes, user: UserId) -> Vec<OffsetDateTime> {
        let mut every = transactions_of(fakes, user).await;
        every.retain(|one| one.is_repeated);
        every.reverse();
        every.iter().map(|one| one.details.occurred_at).collect()
    }

    /// A person whose expense of 1 cent, dated 31 December in Bogotá, repeats.
    async fn renter(fakes: &Fakes) -> (UserId, TransactionDetails) {
        let user = UserId::generate();
        let account = open(fakes, bank(user, 100)).await.id;
        let details = TransactionDetails {
            note: Some(Note::parse("Arriendo").unwrap()),
            ..expense(account, 1, OffsetDateTime::UNIX_EPOCH)
        };
        repeating(fakes, user, details.clone()).await;
        (user, details)
    }

    #[tokio::test]
    async fn each_month_is_recorded_once_at_the_start_of_its_day_and_from_01_00() {
        let fakes = Fakes::default();
        let (user, details) = renter(&fakes).await;
        wait_until(&fakes, datetime!(1970-01-31 05:59:59 UTC));
        assert_eq!(repeated(&fakes).await, (0, 0));
        wait_until(&fakes, datetime!(1970-01-31 06:00 UTC));
        assert_eq!(repeated(&fakes).await, (1, 0));
        assert_eq!(repeated(&fakes).await, (0, 0));

        let recorded = transactions_of(&fakes, user).await;
        let expected = TransactionDetails {
            occurred_at: datetime!(1970-01-31 05:00 UTC),
            ..details
        };
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].details, expected);
        assert!(recorded[0].is_repeated && !recorded[1].is_repeated);
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(98));
    }

    #[tokio::test]
    async fn months_missed_are_each_recorded_on_their_own_day() {
        let fakes = Fakes::default();
        let (user, _) = renter(&fakes).await;
        wait_until(&fakes, datetime!(1970-04-02 12:00 UTC));
        assert_eq!(repeated(&fakes).await, (3, 0));
        assert_eq!(
            repeated_at(&fakes, user).await,
            [
                datetime!(1970-01-31 05:00 UTC),
                datetime!(1970-02-28 05:00 UTC),
                datetime!(1970-03-31 05:00 UTC),
            ]
        );
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(96));
    }

    #[tokio::test]
    async fn a_zone_changed_is_the_one_its_next_day_is_counted_in() {
        let fakes = Fakes::default();
        let (user, _) = renter(&fakes).await;
        fakes.zones.set(user, TimeZone::parse("UTC").unwrap());
        wait_until(&fakes, datetime!(1970-01-31 00:59 UTC));
        assert_eq!(repeated(&fakes).await, (0, 0));
        wait_until(&fakes, datetime!(1970-01-31 01:00 UTC));
        assert_eq!(repeated(&fakes).await, (1, 0));
        let at = repeated_at(&fakes, user).await;
        assert_eq!(at, [datetime!(1970-01-31 00:00 UTC)]);
        assert_eq!(at[0].offset(), UtcOffset::UTC);
    }

    #[tokio::test]
    async fn one_deleted_does_not_come_back_and_one_edited_still_says_it_was_repeated() {
        let fakes = Fakes::default();
        let (user, details) = renter(&fakes).await;
        wait_until(&fakes, datetime!(1970-03-01 12:00 UTC));
        assert_eq!(repeated(&fakes).await, (2, 0));
        let recorded = transactions_of(&fakes, user).await;
        let [february, january] = [&recorded[0], &recorded[1]].map(|one: &Transaction| one.id);

        let id = february;
        let delete = DeleteTransactionInput { user, id };
        fakes.delete_transaction().execute(delete).await.unwrap();
        let edit = EditTransactionInput {
            user,
            id: january,
            details,
        };
        let edited = fakes.edit_transaction().execute(edit).await.unwrap();

        assert!(edited.transaction.is_repeated);
        assert_eq!(repeated(&fakes).await, (0, 0));
        assert_eq!(transactions_of(&fakes, user).await.len(), 2);
    }

    #[tokio::test]
    async fn an_archived_account_records_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 1)).await.id;
        repeating(&fakes, user, expense(account, 1, ago(1))).await;
        close(&fakes, user, account).await;
        fakes.clock.advance(Duration::days(60));
        assert_eq!(repeated(&fakes).await, (0, 0));
        assert_eq!(transactions_of(&fakes, user).await.len(), 1);
    }

    #[tokio::test]
    async fn a_category_archived_since_still_records() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let mine = add(&fakes, category(user, Expense, "Mascotas")).await.id;
        let details = own(expense(account, 1, ago(1)), mine, Expense);
        let sent = repeating(&fakes, user, details).await.details.category;
        retire(&fakes, user, mine).await;
        fakes.clock.advance(Duration::days(31));
        assert_eq!(repeated(&fakes).await, (1, 0));
        let recorded = transactions_of(&fakes, user).await;
        assert_eq!(recorded[0].details.category, sent);
    }

    #[tokio::test]
    async fn who_cannot_record_is_passed_over_and_tried_again_and_holds_no_one() {
        let fakes = Fakes::default();
        let (full, _) = renter(&fakes).await;
        let made = transactions_of(&fakes, full).await.remove(0);
        fakes
            .transactions
            .repeat(full, &made, TRANSACTION_LIMIT - 1);
        let rich = UserId::generate();
        let account = open(&fakes, bank(rich, 0)).await.id;
        repeating(&fakes, rich, income(account, 1, ago(1))).await;
        let most = Balance::new("999999999999999999.99".parse().unwrap()).unwrap();
        fakes.accounts.hold(account, None, most);
        // With the two before, more than one page of the fake, and later by id.
        let mut others = Vec::new();
        for _ in 0..3 {
            others.push(renter(&fakes).await.0);
        }
        wait_until(&fakes, datetime!(1970-01-31 12:00 UTC));

        assert_eq!(repeated(&fakes).await, (3, 2));
        for user in others {
            assert_eq!(repeated_at(&fakes, user).await.len(), 1);
        }
        assert_eq!(repeated(&fakes).await, (0, 2));

        spend(&fakes, rich, expense(account, 1, ago(1))).await;
        assert_eq!(repeated(&fakes).await, (1, 1));
        assert_eq!(repeated_at(&fakes, rich).await.len(), 1);
    }

    #[tokio::test]
    async fn a_failure_of_the_store_fails_the_run() {
        let fakes = Fakes::default();
        let (user, _) = renter(&fakes).await;
        fakes.clock.advance(Duration::days(31));
        let next_on = repetitions_of(&fakes, user).await[0].next_on;
        fakes.repetitions.outage.set(true);
        assert_unavailable(fakes.record_repetitions().execute().await);
        fakes.repetitions.outage.set(false);
        assert_eq!(repetitions_of(&fakes, user).await[0].next_on, next_on);
        assert_eq!(repeated(&fakes).await, (1, 0));
    }

    /// Repetitions that are all due, by id, whose steps end as `step` says of where each stands.
    struct Scripted {
        due: Vec<DueRepetition>,
        step: fn(usize) -> Result<(), CapitalError>,
        /// The one that recorded its month and fails at the next, if any: the others owe one alone.
        fails_after: Option<usize>,
        /// Where each one that a step was asked for stands, in order.
        asked: Mutex<Vec<usize>>,
        recorded: Mutex<Vec<usize>>,
    }

    impl Scripted {
        /// One for each of `users`, in their order.
        fn of(
            users: impl IntoIterator<Item = UserId>,
            step: fn(usize) -> Result<(), CapitalError>,
        ) -> Arc<Self> {
            Arc::new(Self::script(users, step))
        }

        fn script(
            users: impl IntoIterator<Item = UserId>,
            step: fn(usize) -> Result<(), CapitalError>,
        ) -> Self {
            let due = users.into_iter().enumerate().map(|(index, user)| {
                let id = format!("00000000-0000-7000-8000-{index:012}");
                let id = RepetitionId::parse(&id).unwrap();
                DueRepetition { user, id }
            });
            Self {
                due: due.collect(),
                step,
                fails_after: None,
                asked: Mutex::default(),
                recorded: Mutex::default(),
            }
        }

        async fn run(self: &Arc<Self>) -> Result<RecordedRepetitions, CapitalError> {
            let run = RecordRepetitions {
                repetitions: self.clone(),
                clock: Fakes::default().clock,
            };
            run.execute().await
        }

        fn asked(&self) -> Vec<usize> {
            self.asked.lock().unwrap().clone()
        }
    }

    #[async_trait::async_trait]
    impl RepetitionStore for Scripted {
        async fn list(&self, _: UserId) -> Result<Vec<Repetition>, CapitalError> {
            unreachable!("a run lists no one's")
        }

        async fn change(
            &self,
            _: UserId,
            _: RepetitionId,
            _: RepetitionDetails,
            _: OffsetDateTime,
        ) -> Result<Repetition, CapitalError> {
            unreachable!("a run changes none")
        }

        async fn stop(&self, _: UserId, _: RepetitionId) -> Result<(), CapitalError> {
            unreachable!("a run stops none")
        }

        async fn due(
            &self,
            _: OffsetDateTime,
            after: Option<RepetitionId>,
        ) -> Result<Vec<DueRepetition>, CapitalError> {
            let later = self.due.iter().filter(|due| Some(due.id) > after);
            Ok(later.take(2).copied().collect())
        }

        async fn record_next(
            &self,
            due: DueRepetition,
            _: TransactionId,
            _: OffsetDateTime,
        ) -> Result<RepetitionStep, CapitalError> {
            let index = self.due.iter().position(|one| *one == due).unwrap();
            let mut recorded = self.recorded.lock().unwrap();
            if recorded.contains(&index) {
                if self.fails_after == Some(index) {
                    return Err(down());
                }
                return Ok(RepetitionStep::NotDue);
            }
            self.asked.lock().unwrap().push(index);
            (self.step)(index)?;
            recorded.push(index);
            Ok(RepetitionStep::Recorded)
        }
    }

    fn down() -> CapitalError {
        CapitalError::Unavailable("the step failed".into())
    }

    fn people(count: usize) -> impl Iterator<Item = UserId> {
        std::iter::repeat_with(UserId::generate).take(count)
    }

    #[tokio::test]
    async fn a_step_that_fails_holds_no_one_back_and_its_error_ends_the_run() {
        let store = Scripted::of(people(3), |index| match index {
            0 => Err(CapitalError::RecordIdTaken),
            1 => Ok(()),
            _ => Err(down()),
        });
        assert_code(store.run().await, CapitalError::RECORD_ID_TAKEN);
        assert_eq!(*store.recorded.lock().unwrap(), [1]);
        assert_eq!(store.asked(), [0, 1, 2]);
    }

    #[tokio::test]
    async fn five_failures_in_a_row_end_the_run_and_a_step_that_works_starts_the_count_again() {
        let store = Scripted::of(people(9), |_| Err(down()));
        assert_unavailable(store.run().await);
        assert_eq!(store.asked(), [0, 1, 2, 3, 4]);

        // Four fail on each side of the one that works, and the last is reached.
        for works in [
            (|index| if index % 5 == 4 { Ok(()) } else { Err(down()) }) as fn(usize) -> _,
            // One passed over is a store that answers.
            |index| match index {
                4 | 9 => Err(CapitalError::BalanceOutOfRange),
                _ => Err(down()),
            },
        ] {
            let store = Scripted::of(people(10), works);
            assert_unavailable(store.run().await);
            assert_eq!(store.asked().len(), 10);
        }
    }

    #[tokio::test]
    async fn a_month_recorded_starts_the_count_again_though_the_next_one_fails() {
        let works = |index| if index == 0 { Ok(()) } else { Err(down()) };
        let store = Arc::new(Scripted {
            fails_after: Some(0),
            ..Scripted::script(people(6), works)
        });
        assert_unavailable(store.run().await);
        assert_eq!(*store.recorded.lock().unwrap(), [0]);
        assert_eq!(store.asked(), [0, 1, 2, 3, 4]);
    }

    #[tokio::test]
    async fn one_step_tells_that_a_person_is_at_the_limit_and_a_balance_tells_of_one_alone() {
        let [full, other] = [UserId::generate(), UserId::generate()];
        let users = [full, other, full, full];
        for (step, asked, expected) in [
            (
                (|index| match index {
                    1 => Ok(()),
                    _ => Err(CapitalError::TransactionLimitReached),
                }) as fn(usize) -> _,
                vec![0, 1],
                (1, 3),
            ),
            (
                |index| match index {
                    0 => Err(CapitalError::BalanceOutOfRange),
                    _ => Ok(()),
                },
                vec![0, 1, 2, 3],
                (3, 1),
            ),
        ] {
            let store = Scripted::of(users, step);
            let run = store.run().await.unwrap();
            assert_eq!(store.asked(), asked);
            assert_eq!((run.transactions, run.passed_over), expected);
        }
    }
}
