//! `EditTransaction`: every part of a transaction, its kind and its account included (BAR-43 spec
//! §3.2, §3.3).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use super::record_transaction::dated;
use crate::domain::errors::CapitalError;
use crate::domain::transaction::{TransactionDetails, TransactionId};
use crate::ports::{TransactionRecorded, TransactionStore};

/// The transaction and what it is to be, whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditTransactionInput {
    pub user: UserId,
    pub id: TransactionId,
    pub details: TransactionDetails,
}

/// Sets a transaction of the person's to what the input holds, and answers it with the accounts it
/// changed: its own, and the one it left when the edit moved it.
pub struct EditTransaction {
    pub transactions: Arc<dyn TransactionStore>,
    pub clock: Arc<dyn Clock>,
}

impl EditTransaction {
    pub async fn execute(
        &self,
        input: EditTransactionInput,
    ) -> Result<TransactionRecorded, CapitalError> {
        let now = self.clock.now();
        let details = dated(input.details, now)?;
        self.transactions
            .edit(input.user, input.id, details, now)
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::tests::{
        accounts_of, accounts_out_of_reach, add, ago, assert_code, assert_unavailable, balance,
        bank, cash, categories_out_of_reach, category, close, expense, income, open, own, retire,
        spend, transactions_of, transactions_out_of_reach,
    };
    use crate::domain::note::Note;
    use crate::domain::transaction_kind::TransactionKind::{Expense, Income};
    use crate::testing::Fakes;

    async fn edit(
        fakes: &Fakes,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
    ) -> Result<TransactionRecorded, CapitalError> {
        let input = EditTransactionInput { user, id, details };
        fakes.edit_transaction().execute(input).await
    }

    #[tokio::test]
    async fn every_part_changes_and_both_accounts_follow() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let from = open(&fakes, bank(user, 1_000)).await;
        let to = open(&fakes, cash(user, 50)).await;
        let recorded = spend(&fakes, user, expense(from.id, 400, ago(2))).await;
        let details = TransactionDetails {
            note: Some(Note::parse("Reembolso").unwrap()),
            ..income(to.id, 7, ago(1))
        };

        let edited = edit(&fakes, user, recorded.transaction.id, details.clone()).await;

        let edited = edited.unwrap();
        assert_eq!(edited.transaction.id, recorded.transaction.id);
        assert_eq!(edited.transaction.details, details);
        assert_eq!(edited.transaction.currency, to.currency);
        let (account, left) = (edited.accounts.account, edited.accounts.left.unwrap());
        assert_eq!((account.id, account.balance), (to.id, balance(57)));
        assert_eq!((left.id, left.balance), (from.id, balance(1_000)));
        assert_eq!(accounts_of(&fakes, user).await, [left, account]);
        assert_eq!(transactions_of(&fakes, user).await, [edited.transaction]);
    }

    #[tokio::test]
    async fn a_date_ahead_of_the_clock_is_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let recorded = spend(&fakes, user, income(account, 5, ago(1)))
            .await
            .transaction;
        let tomorrow = fakes.clock.now() + Duration::DAY;

        let refused = edit(&fakes, user, recorded.id, income(account, 9, tomorrow)).await;

        assert_code(refused, CapitalError::TRANSACTION_DATE_NOT_VALID);
        assert_eq!(transactions_of(&fakes, user).await, [recorded]);
    }

    #[tokio::test]
    async fn a_transaction_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in transactions_out_of_reach(&fakes).await {
            let account = open(&fakes, bank(user, 0)).await.id;
            let refused = edit(&fakes, user, id, income(account, 1, ago(1))).await;
            assert_code(refused, CapitalError::TRANSACTION_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn an_account_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, account) in accounts_out_of_reach(&fakes).await {
            let mine = open(&fakes, bank(user, 0)).await.id;
            let recorded = spend(&fakes, user, income(mine, 5, ago(1))).await;
            let id = recorded.transaction.id;
            let refused = edit(&fakes, user, id, income(account, 1, ago(1))).await;
            assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);
            assert_eq!(accounts_of(&fakes, user).await, [recorded.accounts.account]);
        }
    }

    #[tokio::test]
    async fn one_of_an_archived_account_is_kept_as_it_is() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let archived = open(&fakes, bank(user, 5)).await.id;
        let other = open(&fakes, bank(user, 0)).await.id;
        let recorded = spend(&fakes, user, expense(archived, 5, ago(1)))
            .await
            .transaction;
        close(&fakes, user, archived).await;

        for account in [archived, other] {
            let refused = edit(&fakes, user, recorded.id, expense(account, 5, ago(1))).await;
            assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);
        }

        assert_eq!(transactions_of(&fakes, user).await, [recorded]);
    }

    #[tokio::test]
    async fn a_category_archived_since_is_kept_and_never_taken_anew() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let mine = add(&fakes, category(user, Expense, "Mascotas")).await.id;
        let with_it = own(expense(account, 1, ago(1)), mine, Expense);
        let has_it = spend(&fakes, user, with_it.clone()).await.transaction.id;
        let lacks_it = spend(&fakes, user, expense(account, 1, ago(1))).await;
        let lacks_it = lacks_it.transaction.id;
        retire(&fakes, user, mine).await;

        let kept = own(expense(account, 9, ago(2)), mine, Expense);
        edit(&fakes, user, has_it, kept).await.unwrap();
        // The other kind's: the id is the same, and the category is not of it.
        let turned = own(income(account, 9, ago(2)), mine, Income);
        for (id, details) in [(lacks_it, with_it.clone()), (has_it, turned)] {
            let refused = edit(&fakes, user, id, details).await;
            assert_code(refused, CapitalError::CATEGORY_NOT_FOUND);
        }
        // Once it left the category, it does not come back.
        edit(&fakes, user, has_it, expense(account, 1, ago(1)))
            .await
            .unwrap();
        let refused = edit(&fakes, user, has_it, with_it).await;
        assert_code(refused, CapitalError::CATEGORY_NOT_FOUND);
    }

    #[tokio::test]
    async fn a_category_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in categories_out_of_reach(&fakes).await {
            let account = open(&fakes, bank(user, 0)).await.id;
            let recorded = spend(&fakes, user, expense(account, 5, ago(1))).await;
            let details = own(expense(account, 1, ago(1)), id, Expense);
            let refused = edit(&fakes, user, recorded.transaction.id, details).await;
            assert_code(refused, CapitalError::CATEGORY_NOT_FOUND);
            // One person asks all three times, each with an account of its own.
            let kept = accounts_of(&fakes, user).await;
            assert!(kept.contains(&recorded.accounts.account));
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        fakes.transactions.outage.set(true);
        let details = income(account, 1, ago(1));
        assert_unavailable(edit(&fakes, user, TransactionId::generate(), details).await);
    }
}
