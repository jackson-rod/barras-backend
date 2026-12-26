//! `RecordTransaction`: an income or an expense, and what it makes of its account (BAR-43 spec §3.2,
//! §3.3).

use std::sync::Arc;

use barras_kernel::{Clock, UserId, record_date};

use crate::domain::claim::{Attempt, ClaimId, Content, Made};
use crate::domain::content;
use crate::domain::errors::CapitalError;
use crate::domain::repetition::RepetitionId;
use crate::domain::transaction::{NewTransaction, TransactionDetails, TransactionId};
use crate::ports::{TransactionRecorded, TransactionStore};

/// The transaction to record, at the instant the person says it happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordTransactionInput {
    pub user: UserId,
    /// The one the app gave it, the same on every try.
    pub id: TransactionId,
    pub details: TransactionDetails,
    /// Whether it starts a repetition, which records it again on its day of every month (BAR-43
    /// spec §3.17).
    pub repeats_monthly: bool,
}

/// Records a transaction of the person's once, however many times it is sent under its id, and
/// answers it with its account after it. The repetition it starts is made with it or not at all.
pub struct RecordTransaction {
    pub transactions: Arc<dyn TransactionStore>,
    pub clock: Arc<dyn Clock>,
}

impl RecordTransaction {
    pub async fn execute(
        &self,
        input: RecordTransactionInput,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        // Read once: the time the date is judged by is the time the account changes at.
        let now = self.clock.now();
        // Before the date is cut to the clock, which is another at the next try.
        let sent = content::of_recording(&input.details, input.repeats_monthly);
        let Attempt { id, sent, judged } = attempt(input.id, input.details, sent, now);
        let repetition = input.repeats_monthly.then(RepetitionId::generate);
        let judged = judged.map(|details| NewTransaction {
            details,
            repetition,
        });
        let attempt = Attempt { id, sent, judged };
        self.transactions.record(input.user, attempt, now).await
    }
}

/// The try at recording `details` under `id`, `sent` as it was, judged at `now`.
pub(super) fn attempt(
    id: TransactionId,
    details: TransactionDetails,
    sent: Content,
    now: time::OffsetDateTime,
) -> Attempt<TransactionId, TransactionDetails> {
    let is_new = ClaimId::from_uuid(id.as_uuid())
        .may_be_new(now)
        .map_err(CapitalError::from);
    Attempt {
        id,
        sent,
        judged: is_new.and_then(|()| dated(details, now)),
    }
}

/// The details at the instant their date is recorded as, by the rule of a movement's date.
pub(super) fn dated(
    details: TransactionDetails,
    now: time::OffsetDateTime,
) -> Result<TransactionDetails, CapitalError> {
    let occurred_at = record_date::recorded_at(details.occurred_at, now)
        .map_err(|_| CapitalError::TransactionDateNotValid)?;
    Ok(TransactionDetails {
        occurred_at,
        ..details
    })
}

#[cfg(test)]
mod tests {
    use barras_kernel::{Currency, TimeZone, uuid_at};
    use time::macros::date;
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::tests::{
        accounts_of, accounts_out_of_reach, add, ago, assert_code, assert_unavailable, balance,
        bank, categories_out_of_reach, category, close, expense, income, open, own, repetitions_of,
        sending, spend, transactions_of,
    };
    use crate::application::{DeleteTransactionInput, EditTransactionInput};
    use crate::domain::limits::{DELETED_LIMIT, REPETITION_LIMIT, TRANSACTION_LIMIT};
    use crate::domain::transaction::Transaction;
    use crate::domain::transaction_kind::TransactionKind::{Expense, Income};
    use crate::testing::Fakes;

    async fn refused(fakes: &Fakes, user: UserId, details: TransactionDetails, code: &str) {
        let input = sending(fakes, user, details);
        assert_code(fakes.record_transaction().execute(input).await, code);
    }

    #[tokio::test]
    async fn the_100001st_transaction_is_refused_and_changes_no_balance() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 100)).await.id;
        let one = || income(account, 1, fakes_now(&fakes));
        let made = spend(&fakes, user, one()).await.transaction;
        let count = TRANSACTION_LIMIT - 2;
        fakes.transactions.repeat(user, &made, count);
        spend(&fakes, user, one()).await;

        let code = CapitalError::TRANSACTION_LIMIT_REACHED;
        refused(&fakes, user, one(), code).await;

        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(102));
    }

    #[tokio::test]
    async fn the_transaction_and_its_account_after_it_are_answered_and_kept() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 1_000)).await;
        fakes.clock.advance(Duration::minutes(5));
        let sent = expense(account.id, 1_250, ago(1));

        let recorded = spend(&fakes, user, sent.clone()).await;

        let transaction = Transaction {
            id: recorded.transaction.id,
            details: sent,
            currency: account.currency,
            is_repeated: false,
        };
        assert_eq!(recorded.transaction, transaction);
        let after = recorded.accounts.account;
        assert_eq!(after.balance, balance(-250));
        assert_eq!(after.opening_balance, Some(balance(1_000)));
        assert_eq!(after.updated_at, fakes_now(&fakes));
        assert_eq!(recorded.accounts.left, None);
        assert_eq!(accounts_of(&fakes, user).await, [after]);
        assert_eq!(transactions_of(&fakes, user).await, [transaction]);
    }

    fn fakes_now(fakes: &Fakes) -> OffsetDateTime {
        fakes.clock.now()
    }

    #[tokio::test]
    async fn a_date_up_to_5_minutes_ahead_is_now_and_one_further_or_before_1900_is_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let now = fakes_now(&fakes);

        let ahead = income(account, 1, now + Duration::minutes(5));
        let recorded = spend(&fakes, user, ahead).await;
        assert_eq!(recorded.transaction.details.occurred_at, now);

        for outside in [now + Duration::minutes(6), ago(365 * 71)] {
            let details = income(account, 1, outside);
            refused(
                &fakes,
                user,
                details,
                CapitalError::TRANSACTION_DATE_NOT_VALID,
            )
            .await;
        }
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(1));
    }

    #[tokio::test]
    async fn an_account_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, account) in accounts_out_of_reach(&fakes).await {
            let details = income(account, 1, ago(1));
            refused(&fakes, user, details, CapitalError::ACCOUNT_NOT_FOUND).await;
        }
    }

    #[tokio::test]
    async fn a_category_out_of_the_person_s_reach_or_of_the_other_kind_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in categories_out_of_reach(&fakes).await {
            let account = open(&fakes, bank(user, 0)).await.id;
            let details = own(expense(account, 1, ago(1)), id, Expense);
            refused(&fakes, user, details, CapitalError::CATEGORY_NOT_FOUND).await;
        }
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let mine = add(&fakes, category(user, Expense, "Mascotas")).await.id;
        let details = own(income(account, 1, ago(1)), mine, Income);
        refused(&fakes, user, details, CapitalError::CATEGORY_NOT_FOUND).await;
        spend(
            &fakes,
            user,
            own(expense(account, 1, ago(1)), mine, Expense),
        )
        .await;
    }

    #[tokio::test]
    async fn a_transaction_past_the_bound_is_refused_and_changes_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, i64::MAX)).await;
        let bound = crate::domain::balance::Balance::new("999999999999999999.99".parse().unwrap());
        fakes.accounts.hold(account.id, None, bound.unwrap());
        let before = accounts_of(&fakes, user).await;

        let details = income(account.id, 1, ago(1));
        refused(&fakes, user, details, CapitalError::BALANCE_OUT_OF_RANGE).await;

        assert_eq!(accounts_of(&fakes, user).await, before);
        assert_eq!(transactions_of(&fakes, user).await, []);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        fakes.transactions.outage.set(true);
        let details = income(account, 1, ago(1));
        let input = sending(&fakes, user, details);
        assert_unavailable(fakes.record_transaction().execute(input).await);
    }

    async fn sent(
        fakes: &Fakes,
        input: &RecordTransactionInput,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        fakes.record_transaction().execute(input.clone()).await
    }

    #[tokio::test]
    async fn the_same_request_twice_records_once_and_answers_it_as_it_is_now() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 100)).await.id;
        let input = sending(&fakes, user, expense(account, 30, ago(1)));

        let Made::First(first) = sent(&fakes, &input).await.unwrap() else {
            panic!("the first try makes it");
        };
        assert_eq!(first.transaction.id, input.id);
        let repeat = sent(&fakes, &input).await.unwrap();

        assert_eq!(repeat, Made::Repeat(first));
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(70));
        assert_eq!(transactions_of(&fakes, user).await.len(), 1);
    }

    #[tokio::test]
    async fn two_equal_expenses_with_two_ids_are_two() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 100)).await.id;
        for _ in 0..2 {
            let input = sending(&fakes, user, expense(account, 30, ago(1)));
            let made = sent(&fakes, &input).await.unwrap();
            assert!(matches!(made, Made::First(_)));
        }
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(40));
    }

    #[tokio::test]
    async fn a_repeat_after_an_edit_answers_the_transaction_as_edited() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [account, other] = [
            open(&fakes, bank(user, 100)).await.id,
            open(&fakes, bank(user, 100)).await.id,
        ];
        let input = sending(&fakes, user, expense(account, 30, ago(1)));
        sent(&fakes, &input).await.unwrap();
        let details = income(other, 5, ago(2));
        let edit = EditTransactionInput {
            user,
            id: input.id,
            details: details.clone(),
        };
        let edited = fakes.edit_transaction().execute(edit).await.unwrap();

        let repeat = sent(&fakes, &input).await.unwrap();

        let Made::Repeat(repeat) = repeat else {
            panic!("a repeat");
        };
        assert_eq!(repeat.transaction.details, details);
        assert_eq!(repeat.accounts.account, edited.accounts.account);
        assert_eq!(repeat.accounts.left, None);
        assert_eq!(accounts_of(&fakes, user).await[1].balance, balance(105));
    }

    #[tokio::test]
    async fn a_repeat_answers_though_the_account_is_archived_or_the_person_is_at_the_limit() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 30)).await.id;
        let input = sending(&fakes, user, expense(account, 30, ago(1)));
        let made = sent(&fakes, &input).await.unwrap().into_record();
        close(&fakes, user, account).await;
        let repeat = sent(&fakes, &input).await.unwrap();
        assert_eq!(repeat, Made::Repeat(made.clone()));

        let count = TRANSACTION_LIMIT;
        fakes.transactions.repeat(user, &made.transaction, count);
        assert!(matches!(
            sent(&fakes, &input).await.unwrap(),
            Made::Repeat(_)
        ));
    }

    // The clock goes back between the two tries, as when another node answers the second: the date
    // it would now refuse was accepted, and is told by what was sent, not by the clock's.
    #[tokio::test]
    async fn a_repeat_of_a_date_ahead_answers_whatever_the_clock_says_then() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::hours(1));
        let account = open(&fakes, bank(user, 100)).await.id;
        let ahead = fakes_now(&fakes) + Duration::minutes(5);
        let input = sending(&fakes, user, expense(account, 30, ahead));
        let first = sent(&fakes, &input).await.unwrap().into_record();
        for later in [Duration::seconds(2), Duration::minutes(-3)] {
            fakes.clock.advance(later);
            let repeat = sent(&fakes, &input).await.unwrap();
            assert_eq!(repeat, Made::Repeat(first.clone()));
        }
    }

    #[tokio::test]
    async fn an_id_too_old_or_too_far_ahead_is_refused_unless_it_is_claimed() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 100)).await.id;
        let input = sending(&fakes, user, expense(account, 30, ago(1)));
        sent(&fakes, &input).await.unwrap();
        fakes.clock.advance(Duration::days(91));

        let repeat = sent(&fakes, &input).await.unwrap();
        assert!(matches!(repeat, Made::Repeat(_)));
        let late = RecordTransactionInput {
            id: TransactionId::from_uuid(uuid_at(OffsetDateTime::UNIX_EPOCH)),
            ..input
        };
        let refused = sent(&fakes, &late).await;
        assert_code(refused, CapitalError::RECORD_ID_NOT_VALID);
        // Made by the machine's clock, half a century after the fakes'.
        let early = RecordTransactionInput {
            id: TransactionId::generate(),
            ..late
        };
        let refused = sent(&fakes, &early).await;
        assert_code(refused, CapitalError::RECORD_ID_NOT_VALID);
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(70));
    }

    #[tokio::test]
    async fn other_content_and_another_person_s_id_answer_the_same_and_change_nothing() {
        let fakes = Fakes::default();
        let (user, other) = (UserId::generate(), UserId::generate());
        let account = open(&fakes, bank(user, 100)).await.id;
        let theirs = open(&fakes, bank(other, 100)).await.id;
        let input = sending(&fakes, user, expense(account, 30, ago(1)));
        sent(&fakes, &input).await.unwrap();

        for (user, details) in [
            (user, expense(account, 31, ago(1))),
            (other, expense(theirs, 30, ago(1))),
            (other, input.details.clone()),
        ] {
            let id = input.id;
            let taken = RecordTransactionInput {
                user,
                id,
                details,
                repeats_monthly: false,
            };
            assert_code(sent(&fakes, &taken).await, CapitalError::RECORD_ID_TAKEN);
        }
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(70));
        assert_eq!(accounts_of(&fakes, other).await[0].balance, balance(100));
    }

    #[tokio::test]
    async fn a_deleted_transaction_stays_gone_for_its_person_and_taken_for_another() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 100)).await.id;
        let input = sending(&fakes, user, expense(account, 30, ago(1)));
        sent(&fakes, &input).await.unwrap();
        let delete = DeleteTransactionInput { user, id: input.id };
        fakes.delete_transaction().execute(delete).await.unwrap();

        let other_content = RecordTransactionInput {
            details: expense(account, 31, ago(1)),
            ..input.clone()
        };
        for again in [&input, &other_content] {
            let refused = sent(&fakes, again).await;
            assert_code(refused, CapitalError::RECORD_DELETED);
        }
        let another_s = RecordTransactionInput {
            user: UserId::generate(),
            ..input
        };
        let refused = sent(&fakes, &another_s).await;
        assert_code(refused, CapitalError::RECORD_ID_TAKEN);
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(100));
        assert_eq!(transactions_of(&fakes, user).await, []);
    }

    #[tokio::test]
    async fn a_first_try_refused_leaves_its_id_free() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 100)).await.id;
        let missing = sending(&fakes, user, expense(account, 30, fakes_now(&fakes)));
        let missing = RecordTransactionInput {
            details: expense(
                crate::domain::account::AccountId::generate(),
                30,
                fakes_now(&fakes),
            ),
            ..missing
        };
        let refused = sent(&fakes, &missing).await;
        assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);

        let corrected = RecordTransactionInput {
            details: expense(account, 30, fakes_now(&fakes)),
            ..missing
        };
        let made = sent(&fakes, &corrected).await.unwrap();
        assert!(matches!(made, Made::First(_)));
    }

    #[tokio::test]
    async fn after_100000_deletions_a_person_records_no_other_until_they_expire() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let made = sending(&fakes, user, income(account, 1, ago(1)));
        let first = sent(&fakes, &made).await.unwrap().into_record();
        let deleted_at = fakes_now(&fakes);
        fakes
            .accounts
            .delete_more(user, DELETED_LIMIT - 1, deleted_at);
        let one = || sending(&fakes, user, income(account, 1, ago(1)));
        let last = one();
        sent(&fakes, &last).await.unwrap();
        let delete = DeleteTransactionInput { user, id: last.id };
        fakes.delete_transaction().execute(delete).await.unwrap();

        fakes.clock.advance(Duration::days(91));
        let refused = sent(&fakes, &one()).await;
        assert_code(refused, CapitalError::TRANSACTION_LIMIT_REACHED);
        let repeat = sent(&fakes, &made).await.unwrap();
        assert_eq!(repeat, Made::Repeat(first));
        let another = UserId::generate();
        let theirs = open(&fakes, bank(another, 0)).await.id;
        spend(&fakes, another, income(theirs, 1, ago(1))).await;

        fakes.clock.advance(Duration::microseconds(1));
        sent(&fakes, &one()).await.unwrap();
    }

    // As one recorded before the claims were.
    #[tokio::test]
    async fn an_id_that_holds_a_transaction_with_no_claim_is_taken() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let input = sending(&fakes, user, income(account, 1, ago(1)));
        let before = Transaction {
            id: input.id,
            details: income(account, 1, ago(1)),
            currency: Currency::COP,
            is_repeated: false,
        };
        fakes.transactions.repeat(user, &before, 1);

        let refused = sent(&fakes, &input).await;

        assert_code(refused, CapitalError::RECORD_ID_TAKEN);
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(0));
    }

    /// The request to record the transaction and repeat it every month.
    fn repeats(fakes: &Fakes, user: UserId, details: TransactionDetails) -> RecordTransactionInput {
        RecordTransactionInput {
            repeats_monthly: true,
            ..sending(fakes, user, details)
        }
    }

    #[tokio::test]
    async fn a_transaction_that_repeats_starts_one_repetition_however_many_times_it_is_sent() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 100)).await.id;
        // 31 December in Bogotá, and 1 January at UTC.
        let input = repeats(&fakes, user, expense(account, 30, fakes_now(&fakes)));

        let made = sent(&fakes, &input).await.unwrap().into_record();
        assert!(matches!(
            sent(&fakes, &input).await.unwrap(),
            Made::Repeat(_)
        ));

        assert!(!made.transaction.is_repeated);
        let started = repetitions_of(&fakes, user).await;
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].details.account, account);
        assert_eq!(started[0].details.amount, input.details.amount);
        assert_eq!(started[0].details.day.get(), 31);
        assert_eq!(started[0].next_on, date!(1970 - 01 - 31));
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(70));
    }

    #[tokio::test]
    async fn a_repetition_s_day_is_that_of_the_person_s_zone() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.zones.set(user, TimeZone::parse("UTC").unwrap());
        let account = open(&fakes, bank(user, 100)).await.id;
        let input = repeats(&fakes, user, expense(account, 30, fakes_now(&fakes)));
        sent(&fakes, &input).await.unwrap();
        let started = repetitions_of(&fakes, user).await;
        assert_eq!(started[0].details.day.get(), 1);
        assert_eq!(started[0].next_on, date!(1970 - 02 - 01));
    }

    #[tokio::test]
    async fn the_same_id_with_and_without_repeating_is_other_content() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 100)).await.id;
        let alone = sending(&fakes, user, expense(account, 30, ago(1)));
        sent(&fakes, &alone).await.unwrap();
        let repeating = RecordTransactionInput {
            repeats_monthly: true,
            ..alone
        };
        let refused = sent(&fakes, &repeating).await;
        assert_code(refused, CapitalError::RECORD_ID_TAKEN);
        assert_eq!(repetitions_of(&fakes, user).await, []);
    }

    #[tokio::test]
    async fn the_51st_repetition_is_refused_with_its_transaction() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        for _ in 0..REPETITION_LIMIT {
            let input = repeats(&fakes, user, income(account, 1, ago(1)));
            sent(&fakes, &input).await.unwrap();
        }

        let input = repeats(&fakes, user, income(account, 1, ago(1)));
        let refused = sent(&fakes, &input).await;

        assert_code(refused, CapitalError::REPETITION_LIMIT_REACHED);
        assert_eq!(repetitions_of(&fakes, user).await.len(), REPETITION_LIMIT);
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(50));
        // Its id is free, and a transaction that does not repeat is still taken.
        let alone = RecordTransactionInput {
            repeats_monthly: false,
            ..input
        };
        assert!(matches!(
            sent(&fakes, &alone).await.unwrap(),
            Made::First(_)
        ));
    }

    #[tokio::test]
    async fn a_transaction_refused_starts_no_repetition() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        open(&fakes, bank(user, 0)).await;
        let missing = crate::domain::account::AccountId::generate();
        let input = repeats(&fakes, user, income(missing, 1, ago(1)));
        let refused = sent(&fakes, &input).await;
        assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);
        assert_eq!(repetitions_of(&fakes, user).await, []);
    }
}
