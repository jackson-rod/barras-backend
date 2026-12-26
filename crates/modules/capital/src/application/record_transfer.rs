//! `RecordTransfer`: money moved between two of a person's accounts (BAR-114 plan R2, R3).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};
use time::OffsetDateTime;

use crate::domain::claim::{Attempt, ClaimId, Made};
use crate::domain::content;
use crate::domain::errors::CapitalError;
use crate::domain::movement_date;
use crate::domain::transfer::{NewTransfer, TransferId, Transferred};
use crate::ports::TransferStore;

/// The transfer to record, at the instant the person says it happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordTransferInput {
    pub user: UserId,
    /// The one the app gave it, the same on every try.
    pub id: TransferId,
    pub transfer: NewTransfer,
}

/// Records a transfer of the person's once, however many times it is sent under its id, and answers
/// it with both accounts after it.
pub struct RecordTransfer {
    pub transfers: Arc<dyn TransferStore>,
    pub clock: Arc<dyn Clock>,
}

impl RecordTransfer {
    pub async fn execute(
        &self,
        input: RecordTransferInput,
    ) -> Result<Made<Transferred>, CapitalError> {
        // Read once: the time the date is judged by is the time the accounts change at.
        let now = self.clock.now();
        // Before the date is cut to the clock, which is another at the next try.
        let sent = content::of_transfer(&input.transfer);
        let is_new = ClaimId::from_uuid(input.id.as_uuid())
            .may_be_new(now)
            .map_err(CapitalError::from);
        let attempt = Attempt {
            id: input.id,
            sent,
            judged: is_new.and_then(|()| dated(input.transfer, now)),
        };
        self.transfers.record(input.user, attempt, now).await
    }
}

/// The transfer with the instant its date is recorded as.
fn dated(transfer: NewTransfer, now: OffsetDateTime) -> Result<NewTransfer, CapitalError> {
    let occurred_at = movement_date::recorded_at(transfer.occurred_at, now)
        .map_err(|_| CapitalError::TransactionDateNotValid)?;
    Ok(NewTransfer {
        occurred_at,
        ..transfer
    })
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::DeleteTransferInput;
    use crate::application::tests::{
        accounts_of, accounts_out_of_reach, ago, assert_code, assert_unavailable, balance, bank,
        cash, close, open, sending_transfer, transfer, transferred, transfers_of,
    };
    use crate::domain::account::AccountId;
    use crate::domain::limits::{DELETED_LIMIT, TRANSFER_LIMIT};
    use crate::domain::transfer::Transfer;
    use crate::testing::Fakes;

    async fn refused(fakes: &Fakes, user: UserId, transfer: NewTransfer, code: &str) {
        let input = sending_transfer(fakes, user, transfer);
        assert_code(fakes.record_transfer().execute(input).await, code);
    }

    /// Two accounts of the person's, in pesos, that hold `cents` each.
    async fn pair(fakes: &Fakes, user: UserId, cents: i64) -> [AccountId; 2] {
        [
            open(fakes, bank(user, cents)).await.id,
            open(fakes, bank(user, cents)).await.id,
        ]
    }

    #[tokio::test]
    async fn the_transfer_and_both_accounts_after_it_are_answered_and_kept() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [from, to] = pair(&fakes, user, 100).await;
        fakes.clock.advance(Duration::minutes(5));

        let done = transferred(&fakes, user, transfer(from, to, 150, ago(1))).await;

        let (left, reached) = (done.sides.from, done.sides.to);
        assert_eq!((left.id, left.balance), (from, balance(-50)));
        assert_eq!((reached.id, reached.balance), (to, balance(250)));
        assert_eq!(left.updated_at, fakes.clock.now());
        assert_eq!(done.transfer.occurred_at, ago(1));
        assert_eq!(accounts_of(&fakes, user).await, [left, reached]);
        assert_eq!(transfers_of(&fakes, user).await, [done.transfer]);
    }

    #[tokio::test]
    async fn a_date_ahead_by_5_minutes_is_now_and_one_further_or_before_1900_is_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [from, to] = pair(&fakes, user, 100).await;
        let now = fakes.clock.now();

        let ahead = transfer(from, to, 1, now + Duration::minutes(5));
        let done = transferred(&fakes, user, ahead).await;
        assert_eq!(done.transfer.occurred_at, now);

        for outside in [now + Duration::minutes(6), ago(365 * 71)] {
            let code = CapitalError::TRANSACTION_DATE_NOT_VALID;
            refused(&fakes, user, transfer(from, to, 1, outside), code).await;
        }
    }

    #[tokio::test]
    async fn an_account_out_of_the_person_s_reach_is_not_found_on_either_side() {
        let fakes = Fakes::default();
        for (user, account) in accounts_out_of_reach(&fakes).await {
            let mine = open(&fakes, bank(user, 5)).await;
            for (from, to) in [(mine.id, account), (account, mine.id)] {
                let code = CapitalError::ACCOUNT_NOT_FOUND;
                refused(&fakes, user, transfer(from, to, 1, ago(1)), code).await;
            }
            let held = accounts_of(&fakes, user).await;
            assert_eq!(held, [mine]);
        }
    }

    #[tokio::test]
    async fn two_currencies_take_two_amounts_and_one_takes_one() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [pesos, more] = pair(&fakes, user, 0).await;
        let dollars = open(&fakes, cash(user, 0)).await.id;
        let written = |new: NewTransfer| NewTransfer {
            received: Some(new.sent),
            ..new
        };
        let code = CapitalError::CONVERTED_AMOUNT_NOT_VALID;
        let bare = transfer(pesos, dollars, 1, ago(1));
        refused(&fakes, user, bare.clone(), code).await;
        let within = written(transfer(pesos, more, 1, ago(1)));
        refused(&fakes, user, within, code).await;

        transferred(&fakes, user, written(bare)).await;
        assert_eq!(transfers_of(&fakes, user).await.len(), 1);
    }

    #[tokio::test]
    async fn the_100001st_transfer_is_refused_and_changes_no_balance() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [from, to] = pair(&fakes, user, 100).await;
        let one = || transfer(from, to, 1, ago(1));
        let made = transferred(&fakes, user, one()).await.transfer;
        fakes.transfers.repeat(user, &made, TRANSFER_LIMIT - 2);
        transferred(&fakes, user, one()).await;

        let code = CapitalError::TRANSFER_LIMIT_REACHED;
        refused(&fakes, user, one(), code).await;

        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(98));
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.transfers.outage.set(true);
        let [from, to] = [AccountId::generate(), AccountId::generate()];
        let input = RecordTransferInput {
            user: UserId::generate(),
            id: TransferId::generate(),
            transfer: transfer(from, to, 1, ago(1)),
        };
        assert_unavailable(fakes.record_transfer().execute(input).await);
    }

    async fn sent(
        fakes: &Fakes,
        input: &RecordTransferInput,
    ) -> Result<Made<Transferred>, CapitalError> {
        fakes.record_transfer().execute(input.clone()).await
    }

    #[tokio::test]
    async fn a_repeat_answers_the_transfer_and_both_accounts_and_moves_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [from, to] = pair(&fakes, user, 100).await;
        // Its date is ahead of the clock's, which has moved on by the second try.
        let ahead = fakes.clock.now() + Duration::seconds(1);
        let input = sending_transfer(&fakes, user, transfer(from, to, 100, ahead));
        let Made::First(first) = sent(&fakes, &input).await.unwrap() else {
            panic!("the first try makes it");
        };
        assert_eq!(first.transfer.id, input.id);
        close(&fakes, user, from).await;
        fakes.clock.advance(Duration::days(91));
        let repeat = sent(&fakes, &input).await.unwrap();
        assert_eq!(repeat, Made::Repeat(first.clone()));

        fakes
            .transfers
            .repeat(user, &first.transfer, TRANSFER_LIMIT);
        let repeat = sent(&fakes, &input).await.unwrap();
        assert_eq!(repeat, Made::Repeat(first));
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(200));
    }

    #[tokio::test]
    async fn an_id_that_is_taken_deleted_or_too_old_moves_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [from, to] = pair(&fakes, user, 100).await;
        let input = sending_transfer(&fakes, user, transfer(from, to, 30, ago(1)));
        sent(&fakes, &input).await.unwrap();
        let other = RecordTransferInput {
            transfer: transfer(from, to, 31, ago(1)),
            ..input.clone()
        };
        let another_s = RecordTransferInput {
            user: UserId::generate(),
            ..input.clone()
        };
        for taken in [&other, &another_s] {
            let refused = sent(&fakes, taken).await;
            assert_code(refused, CapitalError::RECORD_ID_TAKEN);
        }
        let delete = DeleteTransferInput { user, id: input.id };
        fakes.delete_transfer().execute(delete).await.unwrap();
        for again in [&input, &other] {
            assert_code(sent(&fakes, again).await, CapitalError::RECORD_DELETED);
        }
        // Its id is of the machine's clock, half a century after the fakes'.
        let ahead = RecordTransferInput {
            id: TransferId::generate(),
            ..input
        };
        let refused = sent(&fakes, &ahead).await;
        assert_code(refused, CapitalError::RECORD_ID_NOT_VALID);
        let accounts = accounts_of(&fakes, user).await;
        assert!(accounts.iter().all(|kept| kept.balance == balance(100)));
    }

    #[tokio::test]
    async fn after_100000_deletions_of_any_kind_a_person_records_no_transfer() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [from, to] = pair(&fakes, user, 100).await;
        let now = fakes.clock.now();
        fakes.accounts.delete_more(user, DELETED_LIMIT, now);

        let one = transfer(from, to, 1, ago(1));
        let code = CapitalError::TRANSFER_LIMIT_REACHED;
        refused(&fakes, user, one, code).await;
    }

    // As one recorded before the claims were.
    #[tokio::test]
    async fn an_id_that_holds_a_transfer_with_no_claim_is_taken() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [from, to] = pair(&fakes, user, 100).await;
        let one = transfer(from, to, 1, ago(1));
        let made = transferred(&fakes, user, one.clone()).await.transfer;
        let input = sending_transfer(&fakes, user, one);
        let before = Transfer {
            id: input.id,
            ..made
        };
        fakes.transfers.repeat(user, &before, 1);

        assert_code(sent(&fakes, &input).await, CapitalError::RECORD_ID_TAKEN);
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(99));
    }
}
