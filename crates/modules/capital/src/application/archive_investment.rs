//! `ArchiveInvestment`: an investment the person no longer holds, kept for its history (BAR-22
//! spec §3.5, §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::CapitalError;
use crate::domain::investment::InvestmentId;
use crate::ports::InvestmentStore;

/// The investment to archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveInvestmentInput {
    pub user: UserId,
    pub id: InvestmentId,
}

/// Archives an active investment of the person's whose quantity is 0: it leaves the list and no
/// longer counts against `INVESTMENT_LIMIT`, and nothing can change it, or read its movements
/// here, again.
pub struct ArchiveInvestment {
    pub investments: Arc<dyn InvestmentStore>,
    pub clock: Arc<dyn Clock>,
}

impl ArchiveInvestment {
    pub async fn execute(&self, input: ArchiveInvestmentInput) -> Result<(), CapitalError> {
        self.investments
            .archive(input.user, input.id, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::application::tests::{
        ago, assert_code, assert_unavailable, buy, crypto, invest, out_of_reach, record, sell,
    };
    use crate::testing::Fakes;

    #[tokio::test]
    async fn an_investment_that_holds_nothing_leaves_the_list() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let never_held = invest(&fakes, crypto(user)).await.id;
        let sold_out = invest(&fakes, crypto(user)).await.id;
        record(&fakes, user, sold_out, buy("2", "100", ago(2))).await;
        record(&fakes, user, sold_out, sell("2", "110", ago(1))).await;
        let kept = invest(&fakes, crypto(user)).await;

        for id in [never_held, sold_out] {
            let input = ArchiveInvestmentInput { user, id };
            fakes.archive_investment().execute(input).await.unwrap();
        }

        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed, [kept]);
    }

    #[tokio::test]
    async fn an_investment_with_a_quantity_is_refused_and_kept_though_it_is_worth_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = invest(&fakes, crypto(user)).await.id;
        let held = record(&fakes, user, id, buy("0.000000000000000001", "0", ago(1)))
            .await
            .investment;

        let input = ArchiveInvestmentInput { user, id };
        let archived = fakes.archive_investment().execute(input).await;

        assert_code(archived, CapitalError::INVESTMENT_NOT_EMPTY);
        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed, [held]);
    }

    #[tokio::test]
    async fn an_investment_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in out_of_reach(&fakes).await {
            let input = ArchiveInvestmentInput { user, id };
            let archived = fakes.archive_investment().execute(input).await;
            assert_code(archived, CapitalError::INVESTMENT_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = invest(&fakes, crypto(user)).await.id;
        fakes.investments.outage.set(true);
        let input = ArchiveInvestmentInput { user, id };
        assert_unavailable(fakes.archive_investment().execute(input).await);
    }
}
