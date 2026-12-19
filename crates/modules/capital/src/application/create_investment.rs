//! `CreateInvestment`: a new investment of the signed-in person (BAR-22 spec §3.5, §3.18).

use std::sync::Arc;

use barras_kernel::{Clock, Currency, Institution, UserId};

use crate::domain::asset_class::AssetClass;
use crate::domain::errors::CapitalError;
use crate::domain::investment::{Investment, InvestmentId, NewInvestment};
use crate::domain::name::Name;
use crate::ports::InvestmentStore;

/// The investment to create. Its currency is one a person may pick: the boundary checks it, as a
/// field of the request. It has no figures: its movements give them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateInvestmentInput {
    pub user: UserId,
    pub name: Name,
    pub class: AssetClass,
    pub institution: Institution,
    pub currency: Currency,
}

/// Creates an investment under a new id, holding nothing, unless the person has
/// `INVESTMENT_LIMIT` active investments already, and answers it.
pub struct CreateInvestment {
    pub investments: Arc<dyn InvestmentStore>,
    pub clock: Arc<dyn Clock>,
}

impl CreateInvestment {
    pub async fn execute(&self, input: CreateInvestmentInput) -> Result<Investment, CapitalError> {
        let new = NewInvestment {
            id: InvestmentId::generate(),
            name: input.name,
            class: input.class,
            institution: input.institution,
            currency: input.currency,
        };
        self.investments
            .create(input.user, new, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::application::ArchiveInvestmentInput;
    use crate::application::tests::{
        assert_code, assert_holds, assert_unavailable, cdt, crypto, invest,
    };
    use crate::domain::limits::INVESTMENT_LIMIT;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn the_investment_is_created_empty_at_the_clock_s_time_and_listed() {
        let fakes = Fakes::default();
        fakes.clock.advance(Duration::minutes(5));
        let user = UserId::generate();
        let input = cdt(user);

        let investment = invest(&fakes, input.clone()).await;

        let at = OffsetDateTime::UNIX_EPOCH + Duration::minutes(5);
        assert_eq!(
            (&investment.name, investment.class),
            (&input.name, input.class)
        );
        assert_eq!(
            (investment.institution, investment.currency),
            (input.institution, input.currency)
        );
        assert_eq!((investment.created_at, investment.updated_at), (at, at));
        assert_holds(&investment, "0", None, "0");
        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed, [investment]);
    }

    #[tokio::test]
    async fn each_investment_gets_an_id_of_its_own() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let first = invest(&fakes, crypto(user)).await;
        let second = invest(&fakes, crypto(user)).await;
        assert_ne!(first.id, second.id);
    }

    #[tokio::test]
    async fn the_51st_active_investment_is_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for _ in 0..INVESTMENT_LIMIT {
            invest(&fakes, crypto(user)).await;
        }

        let refused = fakes.create_investment().execute(crypto(user)).await;

        assert_code(refused, CapitalError::INVESTMENT_LIMIT_REACHED);
        invest(&fakes, crypto(UserId::generate())).await;
    }

    #[tokio::test]
    async fn an_archived_investment_leaves_room_for_another() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for _ in 1..INVESTMENT_LIMIT {
            invest(&fakes, crypto(user)).await;
        }
        let archive = ArchiveInvestmentInput {
            user,
            id: invest(&fakes, crypto(user)).await.id,
        };
        fakes.archive_investment().execute(archive).await.unwrap();

        invest(&fakes, crypto(user)).await;
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.investments.outage.set(true);
        let created = fakes
            .create_investment()
            .execute(crypto(UserId::generate()))
            .await;
        assert_unavailable(created);
    }
}
