//! `UpdateInvestment`: the name and the institution of an investment (BAR-22 spec §3.5, §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, Institution, UserId};

use crate::domain::errors::CapitalError;
use crate::domain::investment::{Investment, InvestmentChange, InvestmentId};
use crate::domain::name::Name;
use crate::ports::InvestmentStore;

/// The investment and what it is called now. Its class and its currency never change, and its
/// figures follow its movements, so the input has none of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInvestmentInput {
    pub user: UserId,
    pub id: InvestmentId,
    pub name: Name,
    pub institution: Institution,
}

/// Sets an active investment of the person's to what the input holds, and answers it.
pub struct UpdateInvestment {
    pub investments: Arc<dyn InvestmentStore>,
    pub clock: Arc<dyn Clock>,
}

impl UpdateInvestment {
    pub async fn execute(&self, input: UpdateInvestmentInput) -> Result<Investment, CapitalError> {
        let change = InvestmentChange {
            name: input.name,
            institution: input.institution,
        };
        self.investments
            .update(input.user, input.id, change, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::tests::{
        ago, assert_code, assert_unavailable, buy, crypto, invest, name, out_of_reach, record,
    };
    use crate::testing::Fakes;

    fn change(user: UserId, id: InvestmentId) -> UpdateInvestmentInput {
        UpdateInvestmentInput {
            user,
            id,
            name: name("Bitcoin"),
            institution: Institution::Buda,
        }
    }

    #[tokio::test]
    async fn the_investment_takes_the_change_at_the_clock_s_time_and_keeps_its_figures() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = invest(&fakes, crypto(user)).await.id;
        let before = record(&fakes, user, id, buy("2", "100", ago(1)))
            .await
            .investment;
        fakes.clock.advance(Duration::minutes(3));

        let updated = fakes
            .update_investment()
            .execute(change(user, id))
            .await
            .unwrap();

        let expected = Investment {
            name: name("Bitcoin"),
            institution: Institution::Buda,
            updated_at: OffsetDateTime::UNIX_EPOCH + Duration::minutes(3),
            ..before
        };
        assert_eq!(updated, expected);
        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed, [expected]);
    }

    #[tokio::test]
    async fn an_investment_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in out_of_reach(&fakes).await {
            let updated = fakes.update_investment().execute(change(user, id)).await;
            assert_code(updated, CapitalError::INVESTMENT_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = invest(&fakes, crypto(user)).await.id;
        fakes.investments.outage.set(true);
        assert_unavailable(fakes.update_investment().execute(change(user, id)).await);
    }
}
