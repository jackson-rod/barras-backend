//! `ListInvestments`: the investments of the signed-in person (BAR-22 spec §3.5, §3.18).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::CapitalError;
use crate::domain::investment::Investment;
use crate::ports::InvestmentStore;

/// Reads the person's active investments, oldest first, in one query: at most `INVESTMENT_LIMIT`,
/// so with no cursor.
pub struct ListInvestments {
    pub investments: Arc<dyn InvestmentStore>,
}

impl ListInvestments {
    pub async fn execute(&self, user: UserId) -> Result<Vec<Investment>, CapitalError> {
        self.investments.list(user).await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::ArchiveInvestmentInput;
    use crate::application::tests::{assert_unavailable, cdt, crypto, invest};
    use crate::domain::investment::InvestmentId;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn it_holds_the_person_s_active_investments_alone_oldest_first() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::hours(2));
        let newest = invest(&fakes, crypto(user)).await;
        fakes.clock.advance(Duration::hours(-2));
        let oldest = invest(&fakes, cdt(user)).await;
        fakes.clock.advance(Duration::hours(1));
        let archived = invest(&fakes, cdt(user)).await;
        invest(&fakes, crypto(UserId::generate())).await;
        let archive = ArchiveInvestmentInput {
            user,
            id: archived.id,
        };
        fakes.archive_investment().execute(archive).await.unwrap();

        let investments = fakes.list_investments().execute(user).await.unwrap();

        assert_eq!(investments, [oldest, newest]);
    }

    #[tokio::test]
    async fn investments_created_at_the_same_time_come_in_the_order_of_their_ids() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let mut ids: Vec<InvestmentId> = Vec::new();
        for _ in 0..3 {
            ids.push(invest(&fakes, crypto(user)).await.id);
        }
        ids.sort();

        let investments = fakes.list_investments().execute(user).await.unwrap();

        let listed: Vec<InvestmentId> = investments.iter().map(|listed| listed.id).collect();
        assert_eq!(listed, ids);
    }

    #[tokio::test]
    async fn a_person_with_no_investment_has_an_empty_list() {
        let fakes = Fakes::default();
        let investments = fakes.list_investments().execute(UserId::generate()).await;
        assert_eq!(investments.unwrap(), []);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.investments.outage.set(true);
        assert_unavailable(fakes.list_investments().execute(UserId::generate()).await);
    }
}
