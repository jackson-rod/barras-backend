//! `RecordMovement`: a dated event of an investment, and what it makes of it (BAR-22 spec §3.7,
//! §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::claim::{Attempt, ClaimId, Made};
use crate::domain::content;
use crate::domain::errors::CapitalError;
use crate::domain::investment::InvestmentId;
use crate::domain::movement::{MovementId, NewMovement};
use crate::domain::movement_account::NamedAccount;
use crate::domain::movement_date;
use crate::ports::{InvestmentStore, Recorded};

/// The movement to record, at the instant the person says it happened. Its figures are those its
/// kind carries: the boundary checks them, as fields of the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordMovementInput {
    pub user: UserId,
    pub investment: InvestmentId,
    /// The one the app gave it, the same on every try.
    pub id: MovementId,
    pub movement: NewMovement,
    /// The account its money comes out of or goes into, if the person names one.
    pub account: Option<NamedAccount>,
}

/// Records a movement of an active investment of the person's once, however many times it is sent
/// under its id, and answers it with the investment after it, and the account it names after it.
pub struct RecordMovement {
    pub investments: Arc<dyn InvestmentStore>,
    pub clock: Arc<dyn Clock>,
}

impl RecordMovement {
    pub async fn execute(
        &self,
        input: RecordMovementInput,
    ) -> Result<Made<Recorded>, CapitalError> {
        // Read once: the time the date is judged by is the time the investment changes at.
        let now = self.clock.now();
        let RecordMovementInput {
            user,
            investment,
            id,
            movement,
            account,
        } = input;
        let is_new = ClaimId::from_uuid(id.as_uuid())
            .may_be_new(now)
            .map_err(CapitalError::from);
        let attempt = Attempt {
            id,
            // Before the date is cut to the clock, which is another at the next try.
            sent: content::of_movement(investment, &movement, account),
            judged: is_new.and_then(|()| {
                let occurred_at = movement_date::recorded_at(movement.occurred_at(), now)
                    .map_err(|_| CapitalError::MovementDateNotValid)?;
                Ok(movement.record(id, occurred_at))
            }),
        };
        self.investments
            .record(user, investment, attempt, account, now)
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use time::{Duration, OffsetDateTime, UtcOffset};

    use super::*;

    use crate::application::DeleteMovementInput;
    use crate::application::tests::{
        accounts_of, accounts_out_of_reach, ago, assert_code, assert_holds, assert_unavailable,
        balance, bank, buy, cash, cdt, close, crypto, invest, money, movement_id, movements_of,
        open, out_of_reach, price_update, record, record_with, sell, stored_of,
    };
    use crate::domain::limits::{DELETED_LIMIT, MOVEMENT_LIMIT};
    use crate::domain::movement_kind::MovementKind;
    use crate::testing::Fakes;

    const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    #[tokio::test]
    async fn the_movement_and_the_investment_after_it_are_answered_and_kept() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let created = invest(&fakes, crypto(user)).await;
        fakes.clock.advance(Duration::minutes(5));
        let sent = buy("2", "100.5", ago(1));

        let recorded = record(&fakes, user, created.id, sent).await;

        let id = recorded.movement.id();
        assert_eq!(recorded.movement, sent.record(id, ago(1)));
        assert_holds(&recorded.investment, "2", Some("100.5"), "201");
        assert_eq!(
            (
                recorded.investment.created_at,
                recorded.investment.updated_at
            ),
            (NOW, NOW + Duration::minutes(5))
        );
        assert_eq!(
            movements_of(&fakes, user, created.id).await,
            [recorded.movement]
        );
        let listed = stored_of(&fakes, user).await;
        assert_eq!(listed, [recorded.investment]);
    }

    #[tokio::test]
    async fn each_movement_of_a_crypto_moves_its_figures() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = invest(&fakes, crypto(user)).await.id;
        let steps = [
            (buy("2", "100", ago(9)), ("2", "100", "200")),
            (price_update("150", ago(7)), ("2", "150", "300")),
            (sell("0.5", "160", ago(5)), ("1.5", "160", "240")),
            // Back-dated: it adds its quantity, and the latest price by date stays.
            (buy("1", "90", ago(8)), ("2.5", "160", "400")),
        ];
        for (movement, (quantity, price, value)) in steps {
            let after = record(&fakes, user, id, movement).await.investment;
            assert_holds(&after, quantity, Some(price), value);
        }
    }

    #[tokio::test]
    async fn each_movement_of_a_bank_product_moves_its_balance() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = invest(&fakes, cdt(user)).await.id;
        let steps = [
            (MovementKind::Deposit, "1000", "1000"),
            (MovementKind::Interest, "12.34", "1012.34"),
            (MovementKind::Withdrawal, "1012.34", "0"),
        ];
        for (days, (kind, amount, balance)) in (1..4).rev().zip(steps) {
            let movement = money(kind, amount, ago(days));
            let after = record(&fakes, user, id, movement).await.investment;
            assert_holds(&after, balance, Some("1"), balance);
        }
    }

    #[tokio::test]
    async fn a_date_not_valid_is_refused_before_its_investment_is_looked_for() {
        let fakes = Fakes::default();
        for at in [NOW + Duration::minutes(6), ago(36_500)] {
            let input = RecordMovementInput {
                user: UserId::generate(),
                investment: InvestmentId::generate(),
                id: movement_id(&fakes),
                movement: price_update("1", at),
                account: None,
            };
            let recorded = fakes.record_movement().execute(input).await;
            assert_code(recorded, CapitalError::MOVEMENT_DATE_NOT_VALID);
        }
    }

    #[tokio::test]
    async fn one_3_minutes_ahead_is_stored_and_answered_as_the_clock_s() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = invest(&fakes, crypto(user)).await.id;
        let ahead = price_update("1", NOW + Duration::minutes(3));

        let recorded = record(&fakes, user, id, ahead).await;

        assert_eq!(recorded.movement.occurred_at(), NOW);
        assert_eq!(movements_of(&fakes, user, id).await, [recorded.movement]);
    }

    #[tokio::test]
    async fn the_instant_is_answered_in_utc_whatever_the_offset_sent() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = invest(&fakes, crypto(user)).await.id;
        let sent = ago(1).to_offset(UtcOffset::from_hms(-5, 0, 0).unwrap());

        let recorded = record(&fakes, user, id, price_update("1", sent)).await;

        let occurred_at = recorded.movement.occurred_at();
        assert_eq!(
            (occurred_at, occurred_at.offset()),
            (ago(1), UtcOffset::UTC)
        );
    }

    /// A clock that gives another second each time it is read.
    struct RunningClock(AtomicI64);

    impl Clock for RunningClock {
        fn now(&self) -> OffsetDateTime {
            NOW + Duration::seconds(self.0.fetch_add(1, Ordering::SeqCst))
        }
    }

    #[tokio::test]
    async fn the_date_is_judged_by_the_time_the_investment_changes_at() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        let record_movement = RecordMovement {
            investments: fakes.investments.clone(),
            clock: Arc::new(RunningClock(AtomicI64::new(0))),
        };
        let input = RecordMovementInput {
            user,
            investment,
            id: movement_id(&fakes),
            movement: price_update("1", NOW + Duration::minutes(3)),
            account: None,
        };

        let recorded = record_movement.execute(input).await.unwrap().into_record();

        assert_eq!(
            recorded.movement.occurred_at(),
            recorded.investment.updated_at
        );
    }

    #[tokio::test]
    async fn a_refused_movement_changes_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        let held = record(&fakes, user, investment, buy("2", "100", ago(5))).await;
        fakes.clock.advance(Duration::minutes(1));
        let refusals = [
            (
                money(MovementKind::Deposit, "1", ago(1)),
                CapitalError::MOVEMENT_KIND_NOT_ALLOWED,
            ),
            (
                sell("2.1", "100", ago(1)),
                CapitalError::HOLDING_WOULD_BE_NEGATIVE,
            ),
            // Covered by what is held today, and not by what was held at its date.
            (
                sell("1", "100", ago(6)),
                CapitalError::HOLDING_WOULD_BE_NEGATIVE,
            ),
            (
                price_update("500000000000000000", ago(1)),
                CapitalError::HOLDING_OUT_OF_RANGE,
            ),
        ];

        for (movement, code) in refusals {
            let input = RecordMovementInput {
                user,
                investment,
                id: movement_id(&fakes),
                movement,
                account: None,
            };
            assert_code(fakes.record_movement().execute(input).await, code);
        }

        assert_eq!(
            movements_of(&fakes, user, investment).await,
            [held.movement]
        );
        let listed = stored_of(&fakes, user).await;
        assert_eq!(listed, [held.investment]);
    }

    #[tokio::test]
    async fn the_5001st_movement_is_refused_before_it_is_judged() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        for _ in 0..MOVEMENT_LIMIT {
            record(&fakes, user, investment, price_update("1", ago(1))).await;
        }

        // On its own, it would be a sale of what is not held.
        let input = RecordMovementInput {
            user,
            investment,
            id: movement_id(&fakes),
            movement: sell("1", "1", ago(1)),
            account: None,
        };
        let recorded = fakes.record_movement().execute(input).await;

        assert_code(recorded, CapitalError::MOVEMENT_LIMIT_REACHED);
    }

    #[tokio::test]
    async fn after_100000_deletions_of_any_kind_a_person_records_no_movement() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        let now = fakes.clock.now();
        fakes.accounts.delete_more(user, DELETED_LIMIT, now);

        let input = RecordMovementInput {
            user,
            investment,
            id: movement_id(&fakes),
            movement: price_update("1", ago(1)),
            account: None,
        };
        let recorded = fakes.record_movement().execute(input).await;

        assert_code(recorded, CapitalError::MOVEMENT_LIMIT_REACHED);
    }

    #[tokio::test]
    async fn an_investment_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, investment) in out_of_reach(&fakes).await {
            // A movement it would refuse if it were found: no answer tells what class it is of.
            let input = RecordMovementInput {
                user,
                investment,
                id: movement_id(&fakes),
                movement: money(MovementKind::Deposit, "1", ago(1)),
                account: None,
            };
            let recorded = fakes.record_movement().execute(input).await;
            assert_code(recorded, CapitalError::INVESTMENT_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        fakes.investments.outage.set(true);
        let input = RecordMovementInput {
            user,
            investment,
            id: movement_id(&fakes),
            movement: buy("1", "1", ago(1)),
            account: None,
        };
        assert_unavailable(fakes.record_movement().execute(input).await);
    }

    #[tokio::test]
    async fn the_account_named_moves_by_what_the_movement_is_worth_and_is_answered() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 10_000)).await.id;
        let savings = invest(&fakes, cdt(user)).await.id;
        for (kind, amount, left) in [
            (MovementKind::Deposit, "120", -2_000),
            (MovementKind::Withdrawal, "50.5", 3_050),
        ] {
            let sent = money(kind, amount, ago(1));
            let recorded = record_with(&fakes, user, savings, sent, account).await;
            let recorded = recorded.unwrap();
            let after = recorded.account.unwrap();
            assert_eq!((after.id, after.balance), (account, balance(left)));
            assert_eq!(recorded.movement.account().unwrap().id, account);
            assert_eq!(accounts_of(&fakes, user).await, [after]);
            let kept = movements_of(&fakes, user, savings).await;
            assert!(kept.contains(&recorded.movement));
        }
        let without = record(
            &fakes,
            user,
            savings,
            money(MovementKind::Deposit, "1", ago(1)),
        );
        assert_eq!(without.await.account, None);
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(3_050));
    }

    #[tokio::test]
    async fn what_refuses_the_movement_or_its_account_changes_neither() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let dollars = open(&fakes, cash(user, 5)).await;
        let pesos = open(&fakes, bank(user, 5)).await;
        let investment = invest(&fakes, crypto(user)).await;
        let id = investment.id;
        let sold = record_with(&fakes, user, id, sell("1", "1", ago(1)), dollars.id).await;
        assert_code(sold, CapitalError::HOLDING_WOULD_BE_NEGATIVE);
        let bought = record_with(&fakes, user, id, buy("1", "1", ago(1)), pesos.id).await;
        assert_code(bought, CapitalError::CONVERTED_AMOUNT_NOT_VALID);

        assert_eq!(accounts_of(&fakes, user).await, [dollars, pesos]);
        assert_eq!(movements_of(&fakes, user, id).await, []);
        assert_eq!(stored_of(&fakes, user).await, [investment]);
    }

    #[tokio::test]
    async fn an_account_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, account) in accounts_out_of_reach(&fakes).await {
            let savings = invest(&fakes, cdt(user)).await.id;
            let sent = money(MovementKind::Deposit, "1", ago(1));
            let refused = record_with(&fakes, user, savings, sent, account).await;
            assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);
            assert_eq!(movements_of(&fakes, user, savings).await, []);
        }
    }

    async fn sent(
        fakes: &Fakes,
        input: RecordMovementInput,
    ) -> Result<Made<Recorded>, CapitalError> {
        fakes.record_movement().execute(input).await
    }

    /// A buy of 1 coin for 30, paid with the only account of the person's, which opens with 30.
    async fn buying(fakes: &Fakes, user: UserId) -> RecordMovementInput {
        let account = open(fakes, cash(user, 3_000)).await.id;
        RecordMovementInput {
            user,
            investment: invest(fakes, crypto(user)).await.id,
            id: movement_id(fakes),
            // Its date is ahead of the clock's, which has moved on by a second try.
            movement: buy("1", "30", fakes.clock.now() + Duration::seconds(1)),
            account: Some(NamedAccount {
                id: account,
                amount: None,
            }),
        }
    }

    #[tokio::test]
    async fn a_repeat_answers_the_movement_its_investment_and_its_account_as_they_are_now() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let input = buying(&fakes, user).await;
        let Made::First(first) = sent(&fakes, input).await.unwrap() else {
            panic!("the first try makes it");
        };
        assert_eq!(first.movement.id(), input.id);
        close(&fakes, user, input.account.unwrap().id).await;
        fakes.clock.advance(Duration::days(91));
        let sold = sell("1", "40", ago(-1));
        let after = record(&fakes, user, input.investment, sold).await;

        let repeat = sent(&fakes, input).await.unwrap();

        let now = Recorded {
            investment: after.investment,
            ..first
        };
        assert_eq!(repeat, Made::Repeat(now));
        let kept = movements_of(&fakes, user, input.investment).await;
        assert_eq!(kept.len(), 2);
    }

    #[tokio::test]
    async fn an_id_that_is_taken_deleted_or_too_old_moves_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let input = buying(&fakes, user).await;
        sent(&fakes, input).await.unwrap();
        let another_coin = RecordMovementInput {
            investment: invest(&fakes, crypto(user)).await.id,
            ..input
        };
        let unpaid = RecordMovementInput {
            account: None,
            ..input
        };
        let another_s = RecordMovementInput {
            user: UserId::generate(),
            ..input
        };
        for taken in [another_coin, unpaid, another_s] {
            let refused = sent(&fakes, taken).await;
            assert_code(refused, CapitalError::RECORD_ID_TAKEN);
        }
        let delete = DeleteMovementInput {
            user,
            investment: input.investment,
            movement: input.id,
        };
        fakes.delete_movement().execute(delete).await.unwrap();
        for again in [input, another_coin] {
            assert_code(sent(&fakes, again).await, CapitalError::RECORD_DELETED);
        }
        // Its id is of the machine's clock, half a century after the fakes'.
        let ahead = RecordMovementInput {
            id: MovementId::generate(),
            ..input
        };
        let refused = sent(&fakes, ahead).await;
        assert_code(refused, CapitalError::RECORD_ID_NOT_VALID);
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(3_000));
        assert_eq!(movements_of(&fakes, user, input.investment).await, []);
    }
}
