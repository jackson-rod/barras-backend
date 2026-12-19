//! `ListMovements`: the movements of an investment, newest first, a page at a time (BAR-22 spec
//! §3.7, §3.18).

use std::sync::Arc;

use barras_kernel::{Page, PageLimit, UserId};

use crate::domain::errors::CapitalError;
use crate::domain::investment::InvestmentId;
use crate::domain::movement::Movement;
use crate::domain::movement_key::MovementKey;
use crate::ports::InvestmentStore;

/// The investment whose movements to list, how many, and the last one of the page before, which
/// the boundary decodes from its cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListMovementsInput {
    pub user: UserId,
    pub investment: InvestmentId,
    pub limit: PageLimit,
    pub after: Option<MovementKey>,
}

/// Reads a page of the movements of an active investment of the person's, newest first, by date
/// and then by id.
pub struct ListMovements {
    pub investments: Arc<dyn InvestmentStore>,
}

impl ListMovements {
    pub async fn execute(&self, input: ListMovementsInput) -> Result<Page<Movement>, CapitalError> {
        self.investments
            .movements(input.user, input.investment, input.limit, input.after)
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::cmp::Reverse;

    use super::*;

    use crate::application::DeleteMovementInput;
    use crate::application::tests::{
        ago, assert_code, assert_unavailable, crypto, invest, out_of_reach, price_update, record,
    };
    use crate::testing::Fakes;

    fn first(user: UserId, investment: InvestmentId, limit: u32) -> ListMovementsInput {
        ListMovementsInput {
            user,
            investment,
            limit: PageLimit::new(limit).unwrap(),
            after: None,
        }
    }

    /// The page after `page`, as the boundary asks for it.
    fn next(page: &Page<Movement>, input: ListMovementsInput) -> ListMovementsInput {
        let cursor = page.next.as_ref().unwrap();
        ListMovementsInput {
            after: Some(MovementKey::decode(cursor.as_str()).unwrap()),
            ..input
        }
    }

    #[tokio::test]
    async fn the_pages_hold_every_movement_once_newest_first_then_by_id() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        let mut expected = Vec::new();
        // Three at one instant, which the edge of the first page falls within.
        for days in [2, 1, 2, 3, 2] {
            let movement = price_update("1", ago(days));
            expected.push(record(&fakes, user, investment, movement).await.movement);
        }
        expected.sort_by_key(|movement| Reverse((movement.occurred_at(), movement.id())));

        let mut input = first(user, investment, 2);
        let mut pages = Vec::new();
        for _ in 0..2 {
            let page = fakes.list_movements().execute(input).await.unwrap();
            input = next(&page, input);
            pages.push(page.items);
        }
        let last = fakes.list_movements().execute(input).await.unwrap();
        pages.push(last.items);

        assert_eq!(pages, [&expected[..2], &expected[2..4], &expected[4..]]);
        assert_eq!(last.next, None);
    }

    #[tokio::test]
    async fn a_page_that_ends_with_the_last_movement_has_no_next() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        for days in 1..=2 {
            record(&fakes, user, investment, price_update("1", ago(days))).await;
        }

        let input = first(user, investment, 2);
        let page = fakes.list_movements().execute(input).await.unwrap();

        assert_eq!((page.items.len(), page.next), (2, None));
    }

    #[tokio::test]
    async fn a_page_goes_on_from_a_movement_deleted_since() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        let older = record(&fakes, user, investment, price_update("1", ago(2))).await;
        let newer = record(&fakes, user, investment, price_update("1", ago(1))).await;
        let input = first(user, investment, 1);
        let page = fakes.list_movements().execute(input).await.unwrap();
        assert_eq!(page.items, [newer.movement]);
        let delete = DeleteMovementInput {
            user,
            investment,
            movement: newer.movement.id(),
        };
        fakes.delete_movement().execute(delete).await.unwrap();

        let rest = fakes.list_movements().execute(next(&page, input)).await;

        assert_eq!(rest.unwrap().items, [older.movement]);
    }

    #[tokio::test]
    async fn an_investment_with_no_movement_has_an_empty_page() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;

        let input = first(user, investment, 20);
        let page = fakes.list_movements().execute(input).await.unwrap();

        assert_eq!((page.items, page.next), (Vec::new(), None));
    }

    #[tokio::test]
    async fn an_investment_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, investment) in out_of_reach(&fakes).await {
            let input = first(user, investment, 20);
            let page = fakes.list_movements().execute(input).await;
            assert_code(page, CapitalError::INVESTMENT_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let investment = invest(&fakes, crypto(user)).await.id;
        fakes.investments.outage.set(true);
        let input = first(user, investment, 20);
        assert_unavailable(fakes.list_movements().execute(input).await);
    }
}
