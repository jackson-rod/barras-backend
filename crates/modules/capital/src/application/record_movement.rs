//! `RecordMovement`: a dated event of an investment, and what it makes of it (BAR-22 spec §3.7,
//! §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::CapitalError;
use crate::domain::investment::InvestmentId;
use crate::domain::movement::{MovementId, NewMovement};
use crate::domain::movement_date;
use crate::ports::{InvestmentStore, Recorded};

/// The movement to record, at the instant the person says it happened. Its figures are those its
/// kind carries: the boundary checks them, as fields of the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordMovementInput {
    pub user: UserId,
    pub investment: InvestmentId,
    pub movement: NewMovement,
}

/// Records a movement of an active investment of the person's under a new id, and answers it with
/// the investment after it.
pub struct RecordMovement {
    pub investments: Arc<dyn InvestmentStore>,
    pub clock: Arc<dyn Clock>,
}

impl RecordMovement {
    pub async fn execute(&self, input: RecordMovementInput) -> Result<Recorded, CapitalError> {
        // Read once: the time the date is judged by is the time the investment changes at.
        let now = self.clock.now();
        let occurred_at = movement_date::recorded_at(input.movement.occurred_at(), now)
            .map_err(|_| CapitalError::MovementDateNotValid)?;
        let movement = input.movement.record(MovementId::generate(), occurred_at);
        self.investments
            .record(input.user, input.investment, movement, now)
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use time::{Duration, OffsetDateTime, UtcOffset};

    use super::*;

    use crate::application::tests::{
        ago, assert_code, assert_holds, assert_unavailable, buy, cdt, crypto, invest, money,
        movements_of, out_of_reach, price_update, record, sell, stored_of,
    };
    use crate::domain::limits::MOVEMENT_LIMIT;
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
    async fn a_date_not_valid_is_refused_and_reaches_no_store() {
        let fakes = Fakes::default();
        // Were the store reached, the answer would be that it is down.
        fakes.investments.outage.set(true);
        for at in [NOW + Duration::minutes(6), ago(36_500)] {
            let input = RecordMovementInput {
                user: UserId::generate(),
                investment: InvestmentId::generate(),
                movement: price_update("1", at),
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
            movement: price_update("1", NOW + Duration::minutes(3)),
        };

        let recorded = record_movement.execute(input).await.unwrap();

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
                movement,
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
            movement: sell("1", "1", ago(1)),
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
                movement: money(MovementKind::Deposit, "1", ago(1)),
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
            movement: buy("1", "1", ago(1)),
        };
        assert_unavailable(fakes.record_movement().execute(input).await);
    }
}
