//! `DeleteMovement`: a movement recorded by mistake, taken back (BAR-22 spec §3.7, §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::CapitalError;
use crate::domain::investment::{Investment, InvestmentId};
use crate::domain::movement::MovementId;
use crate::ports::InvestmentStore;

/// The movement to delete, and the investment it is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteMovementInput {
    pub user: UserId,
    pub investment: InvestmentId,
    pub movement: MovementId,
}

/// Deletes a movement of an active investment of the person's, and answers the investment as the
/// rest of its movements leave it.
pub struct DeleteMovement {
    pub investments: Arc<dyn InvestmentStore>,
    pub clock: Arc<dyn Clock>,
}

impl DeleteMovement {
    pub async fn execute(&self, input: DeleteMovementInput) -> Result<Investment, CapitalError> {
        self.investments
            .delete(
                input.user,
                input.investment,
                input.movement,
                self.clock.now(),
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::tests::{
        ago, assert_code, assert_holds, assert_unavailable, buy, crypto, invest, movements_of,
        out_of_reach, price_update, record, sell,
    };
    use crate::testing::Fakes;

    #[tokio::test]
    async fn the_investment_is_left_as_the_rest_of_its_movements_give_it() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        let bought = record(&fakes, user, investment, buy("2", "100", ago(3))).await;
        let more = record(&fakes, user, investment, buy("1", "130", ago(2))).await;
        let priced = record(&fakes, user, investment, price_update("150", ago(1))).await;
        assert_holds(&priced.investment, "3", Some("150"), "450");
        fakes.clock.advance(Duration::minutes(5));
        let steps = [
            (priced, ("3", Some("130"), "390")),
            (bought, ("1", Some("130"), "130")),
            (more, ("0", None, "0")),
        ];

        for (recorded, (quantity, last_price, value)) in steps {
            let movement = recorded.movement.id();
            let input = DeleteMovementInput {
                user,
                investment,
                movement,
            };
            let after = fakes.delete_movement().execute(input).await.unwrap();

            assert_holds(&after, quantity, last_price, value);
            assert_eq!(
                after.updated_at,
                OffsetDateTime::UNIX_EPOCH + Duration::minutes(5)
            );
            let kept = movements_of(&fakes, user, investment).await;
            assert!(kept.iter().all(|kept| kept.id() != movement));
            let listed = fakes.list_investments().execute(user).await.unwrap();
            assert_eq!(listed, [after]);
        }
        assert_eq!(movements_of(&fakes, user, investment).await, []);
    }

    #[tokio::test]
    async fn a_movement_the_rest_cannot_stand_without_is_refused_and_kept() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        // The purchase covers the sale after it, and the last price hides one mistyped.
        let bought = record(&fakes, user, investment, buy("3", "1", ago(4))).await;
        record(&fakes, user, investment, sell("1", "1", ago(3))).await;
        let priced = record(&fakes, user, investment, price_update("1", ago(1))).await;
        let mistyped = price_update("900000000000000000", ago(2));
        let held = record(&fakes, user, investment, mistyped).await.investment;
        let kept = movements_of(&fakes, user, investment).await;
        fakes.clock.advance(Duration::minutes(1));

        for (refused, code) in [
            (bought, CapitalError::HOLDING_WOULD_BE_NEGATIVE),
            (priced, CapitalError::HOLDING_OUT_OF_RANGE),
        ] {
            let input = DeleteMovementInput {
                user,
                investment,
                movement: refused.movement.id(),
            };
            assert_code(fakes.delete_movement().execute(input).await, code);
        }

        assert_eq!(movements_of(&fakes, user, investment).await, kept);
        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed, [held]);
    }

    #[tokio::test]
    async fn a_movement_the_investment_lacks_is_not_found() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        let deleted = record(&fakes, user, investment, buy("1", "1", ago(1))).await;
        let other = invest(&fakes, crypto(user)).await.id;
        let of_another = record(&fakes, user, other, buy("1", "1", ago(1))).await;
        let delete = |movement| DeleteMovementInput {
            user,
            investment,
            movement,
        };
        let first = delete(deleted.movement.id());
        fakes.delete_movement().execute(first).await.unwrap();

        for movement in [
            deleted.movement.id(),
            of_another.movement.id(),
            MovementId::generate(),
        ] {
            let again = fakes.delete_movement().execute(delete(movement)).await;
            assert_code(again, CapitalError::MOVEMENT_NOT_FOUND);
        }

        assert_eq!(
            movements_of(&fakes, user, other).await,
            [of_another.movement]
        );
    }

    #[tokio::test]
    async fn an_investment_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, investment) in out_of_reach(&fakes).await {
            let input = DeleteMovementInput {
                user,
                investment,
                movement: MovementId::generate(),
            };
            let deleted = fakes.delete_movement().execute(input).await;
            assert_code(deleted, CapitalError::INVESTMENT_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        let recorded = record(&fakes, user, investment, buy("1", "1", ago(1))).await;
        fakes.investments.outage.set(true);
        let input = DeleteMovementInput {
            user,
            investment,
            movement: recorded.movement.id(),
        };
        assert_unavailable(fakes.delete_movement().execute(input).await);
    }
}
