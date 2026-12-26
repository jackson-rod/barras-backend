//! `RecordRepetitions`: what people asked to repeat is recorded on its day, without asking again
//! (BAR-43 spec §3.17; BAR-115 plan R5 to R8; ADR-0059).

use std::sync::Arc;

use barras_kernel::Clock;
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

/// Records every month that is due of everyone's repetitions, page by page until none is left. Each
/// is a step of its own, so a failure of the store keeps what was recorded before it, and a run
/// after it, or beside it, records only what is still due.
pub struct RecordRepetitions {
    pub repetitions: Arc<dyn RepetitionStore>,
    pub clock: Arc<dyn Clock>,
}

impl RecordRepetitions {
    pub async fn execute(&self) -> Result<RecordedRepetitions, CapitalError> {
        let now = self.clock.now();
        let mut run = RecordedRepetitions::default();
        let mut after = None;
        loop {
            // By id, never from the start: one that is passed over stays due, and would come again.
            let page = self.repetitions.due(now, after).await?;
            let Some(last) = page.last() else {
                return Ok(run);
            };
            after = Some(last.id);
            for due in page {
                self.catch_up(due, now, &mut run).await?;
            }
        }
    }

    /// Records the repetition's months that are due, the oldest first, one a step.
    async fn catch_up(
        &self,
        due: DueRepetition,
        now: OffsetDateTime,
        run: &mut RecordedRepetitions,
    ) -> Result<(), CapitalError> {
        loop {
            let id = TransactionId::generate();
            match self.repetitions.record_next(due, id, now).await {
                Ok(RepetitionStep::Recorded) => run.transactions += 1,
                Ok(RepetitionStep::NotDue) => return Ok(()),
                // Only their person can make room, so the others do not wait for them.
                Err(CapitalError::TransactionLimitReached | CapitalError::BalanceOutOfRange) => {
                    run.passed_over += 1;
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{TimeZone, UserId};
    use time::macros::datetime;
    use time::{Duration, UtcOffset};

    use super::*;
    use crate::application::tests::{
        accounts_of, add, ago, assert_unavailable, balance, bank, category, close, expense, income,
        open, own, repeated, repeating, repetitions_of, retire, spend, transactions_of,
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

    /// A store that finds one due, then fails to record it.
    struct FailsToRecord;

    #[async_trait::async_trait]
    impl RepetitionStore for FailsToRecord {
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
            _: Option<RepetitionId>,
        ) -> Result<Vec<DueRepetition>, CapitalError> {
            Ok(vec![DueRepetition {
                user: UserId::generate(),
                id: RepetitionId::generate(),
            }])
        }

        async fn record_next(
            &self,
            _: DueRepetition,
            _: TransactionId,
            _: OffsetDateTime,
        ) -> Result<RepetitionStep, CapitalError> {
            Err(CapitalError::Unavailable("the step failed".into()))
        }
    }

    #[tokio::test]
    async fn a_step_that_fails_is_not_one_passed_over() {
        let run = RecordRepetitions {
            repetitions: Arc::new(FailsToRecord),
            clock: Fakes::default().clock,
        };
        assert_unavailable(run.execute().await);
    }
}
