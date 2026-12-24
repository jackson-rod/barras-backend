//! `RecordTransaction`: an income or an expense, and what it makes of its account (BAR-43 spec §3.2,
//! §3.3).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::CapitalError;
use crate::domain::movement_date;
use crate::domain::transaction::{TransactionDetails, TransactionId};
use crate::ports::{TransactionRecorded, TransactionStore};

/// The transaction to record, at the instant the person says it happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordTransactionInput {
    pub user: UserId,
    pub details: TransactionDetails,
}

/// Records a transaction of the person's under a new id, and answers it with its account after it.
pub struct RecordTransaction {
    pub transactions: Arc<dyn TransactionStore>,
    pub clock: Arc<dyn Clock>,
}

impl RecordTransaction {
    pub async fn execute(
        &self,
        input: RecordTransactionInput,
    ) -> Result<TransactionRecorded, CapitalError> {
        // Read once: the time the date is judged by is the time the account changes at.
        let now = self.clock.now();
        let details = dated(input.details, now)?;
        self.transactions
            .record(input.user, TransactionId::generate(), details, now)
            .await
    }
}

/// The details at the instant their date is recorded as, by the rule of a movement's date.
pub(super) fn dated(
    details: TransactionDetails,
    now: time::OffsetDateTime,
) -> Result<TransactionDetails, CapitalError> {
    let occurred_at = movement_date::recorded_at(details.occurred_at, now)
        .map_err(|_| CapitalError::TransactionDateNotValid)?;
    Ok(TransactionDetails {
        occurred_at,
        ..details
    })
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::tests::{
        accounts_of, accounts_out_of_reach, add, ago, assert_code, assert_unavailable, balance,
        bank, categories_out_of_reach, category, expense, income, open, own, spend,
        transactions_of,
    };
    use crate::domain::limits::TRANSACTION_LIMIT;
    use crate::domain::transaction::Transaction;
    use crate::domain::transaction_kind::TransactionKind::{Expense, Income};
    use crate::testing::Fakes;

    async fn refused(fakes: &Fakes, user: UserId, details: TransactionDetails, code: &str) {
        let input = RecordTransactionInput { user, details };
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
        let input = RecordTransactionInput { user, details };
        assert_unavailable(fakes.record_transaction().execute(input).await);
    }
}
