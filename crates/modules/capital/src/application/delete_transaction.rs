//! `DeleteTransaction`: a transaction gone for good, and its account without it (BAR-43 spec §3.2,
//! §3.3).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::account::Account;
use crate::domain::errors::CapitalError;
use crate::domain::transaction::TransactionId;
use crate::ports::TransactionStore;

/// The transaction to delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteTransactionInput {
    pub user: UserId,
    pub id: TransactionId,
}

/// Deletes a transaction of the person's, and answers its account after it.
pub struct DeleteTransaction {
    pub transactions: Arc<dyn TransactionStore>,
    pub clock: Arc<dyn Clock>,
}

impl DeleteTransaction {
    pub async fn execute(&self, input: DeleteTransactionInput) -> Result<Account, CapitalError> {
        self.transactions
            .delete(input.user, input.id, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::application::tests::{
        accounts_of, ago, assert_code, assert_unavailable, balance, bank, close, expense, income,
        open, spend, transactions_of, transactions_out_of_reach,
    };
    use crate::testing::Fakes;

    async fn delete(
        fakes: &Fakes,
        user: UserId,
        id: TransactionId,
    ) -> Result<Account, CapitalError> {
        let input = DeleteTransactionInput { user, id };
        fakes.delete_transaction().execute(input).await
    }

    #[tokio::test]
    async fn the_transaction_goes_its_account_is_answered_and_a_second_time_finds_none() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 1_000)).await.id;
        let gone = spend(&fakes, user, expense(account, 400, ago(1)))
            .await
            .transaction;
        let kept = spend(&fakes, user, income(account, 1, ago(2)))
            .await
            .transaction;

        let after = delete(&fakes, user, gone.id).await.unwrap();

        assert_eq!((after.id, after.balance), (account, balance(1_001)));
        assert_eq!(after.opening_balance, Some(balance(1_000)));
        assert_eq!(
            accounts_of(&fakes, user).await,
            std::slice::from_ref(&after)
        );
        assert_eq!(transactions_of(&fakes, user).await, [kept]);
        let again = delete(&fakes, user, gone.id).await;
        assert_code(again, CapitalError::TRANSACTION_NOT_FOUND);
        assert_eq!(accounts_of(&fakes, user).await, [after]);
    }

    #[tokio::test]
    async fn a_transaction_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in transactions_out_of_reach(&fakes).await {
            let refused = delete(&fakes, user, id).await;
            assert_code(refused, CapitalError::TRANSACTION_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn one_of_an_archived_account_stays() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 5)).await.id;
        let recorded = spend(&fakes, user, expense(account, 5, ago(1)))
            .await
            .transaction;
        close(&fakes, user, account).await;

        let refused = delete(&fakes, user, recorded.id).await;

        assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);
        assert_eq!(transactions_of(&fakes, user).await, [recorded]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.transactions.outage.set(true);
        let user = UserId::generate();
        assert_unavailable(delete(&fakes, user, TransactionId::generate()).await);
    }
}
