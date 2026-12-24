//! `DeleteTransfer`: a transfer gone for good, and its accounts without it (BAR-114 plan R4).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::CapitalError;
use crate::domain::transfer::{TransferId, TransferSides};
use crate::ports::TransferStore;

/// The transfer to delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteTransferInput {
    pub user: UserId,
    pub id: TransferId,
}

/// Deletes a transfer of the person's, and answers both accounts after it.
pub struct DeleteTransfer {
    pub transfers: Arc<dyn TransferStore>,
    pub clock: Arc<dyn Clock>,
}

impl DeleteTransfer {
    pub async fn execute(&self, input: DeleteTransferInput) -> Result<TransferSides, CapitalError> {
        self.transfers
            .delete(input.user, input.id, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::application::tests::{
        accounts_of, ago, assert_code, assert_unavailable, balance, bank, close, open, transfer,
        transferred, transfers_of,
    };
    use crate::testing::Fakes;

    async fn delete(
        fakes: &Fakes,
        user: UserId,
        id: TransferId,
    ) -> Result<TransferSides, CapitalError> {
        let input = DeleteTransferInput { user, id };
        fakes.delete_transfer().execute(input).await
    }

    #[tokio::test]
    async fn the_transfer_goes_both_accounts_are_answered_and_a_second_time_finds_none() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let from = open(&fakes, bank(user, 100)).await.id;
        let to = open(&fakes, bank(user, 0)).await.id;
        let gone = transferred(&fakes, user, transfer(from, to, 30, ago(1))).await;
        let kept = transferred(&fakes, user, transfer(to, from, 5, ago(2))).await;

        let after = delete(&fakes, user, gone.transfer.id).await.unwrap();

        assert_eq!(after.from.balance, balance(105));
        assert_eq!(after.to.balance, balance(-5));
        assert_eq!(accounts_of(&fakes, user).await, [after.from, after.to]);
        assert_eq!(transfers_of(&fakes, user).await, [kept.transfer]);
        let again = delete(&fakes, user, gone.transfer.id).await;
        assert_code(again, CapitalError::TRANSFER_NOT_FOUND);
    }

    #[tokio::test]
    async fn another_person_s_and_none_are_not_found() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let from = open(&fakes, bank(user, 100)).await.id;
        let to = open(&fakes, bank(user, 0)).await.id;
        let done = transferred(&fakes, user, transfer(from, to, 30, ago(1))).await;

        for (user, id) in [
            (UserId::generate(), done.transfer.id),
            (user, TransferId::generate()),
        ] {
            let refused = delete(&fakes, user, id).await;
            assert_code(refused, CapitalError::TRANSFER_NOT_FOUND);
        }
        assert_eq!(transfers_of(&fakes, user).await, [done.transfer]);
    }

    #[tokio::test]
    async fn one_with_an_archived_account_on_either_side_stays() {
        for archived in [0, 1] {
            let fakes = Fakes::default();
            let user = UserId::generate();
            let from = open(&fakes, bank(user, 30)).await.id;
            let to = open(&fakes, bank(user, -30)).await.id;
            let done = transferred(&fakes, user, transfer(from, to, 30, ago(1))).await;
            close(&fakes, user, [from, to][archived]).await;
            let left = accounts_of(&fakes, user).await;

            let refused = delete(&fakes, user, done.transfer.id).await;

            assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);
            assert_eq!(accounts_of(&fakes, user).await, left);
            assert_eq!(transfers_of(&fakes, user).await, [done.transfer]);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.transfers.outage.set(true);
        let refused = delete(&fakes, UserId::generate(), TransferId::generate()).await;
        assert_unavailable(refused);
    }
}
