//! `CreateInvestment`: a new investment of the signed-in person (BAR-22 spec §3.5, §3.18), which may
//! follow an instrument of markets' catalog (BAR-33 plan R8).

use std::sync::Arc;

use barras_kernel::{Clock, Currency, Institution, InstrumentId, UserId};

use crate::domain::asset_class::AssetClass;
use crate::domain::errors::CapitalError;
use crate::domain::investment::{Investment, InvestmentId, NewInvestment};
use crate::domain::linking::{self, LinkRequest};
use crate::domain::name::Name;
use crate::ports::{InstrumentCatalog, InvestmentStore};

/// The investment to create. Its currency is one a person may pick: the boundary checks it, as a
/// field of the request. It has no figures: its movements give them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateInvestmentInput {
    pub user: UserId,
    pub name: Name,
    pub class: AssetClass,
    pub institution: Institution,
    pub currency: Currency,
    /// The instrument it is to follow, `None` for none.
    pub instrument: Option<InstrumentId>,
}

/// Creates an investment under a new id, holding nothing, unless its link does not hold
/// (`linking::decide`) or the person has `INVESTMENT_LIMIT` active investments already, and
/// answers it. It asks the catalog only for an instrument given.
pub struct CreateInvestment {
    pub investments: Arc<dyn InvestmentStore>,
    pub catalog: Arc<dyn InstrumentCatalog>,
    pub clock: Arc<dyn Clock>,
}

impl CreateInvestment {
    pub async fn execute(&self, input: CreateInvestmentInput) -> Result<Investment, CapitalError> {
        let requested = match input.instrument {
            Some(id) => Some(LinkRequest {
                id,
                listed: self.catalog.listed(id).await?,
            }),
            None => None,
        };
        let new = NewInvestment {
            id: InvestmentId::generate(),
            instrument: linking::decide(input.class, input.currency, None, requested)?,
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

    /// `input` asking to follow the instrument of `id`.
    fn following(input: CreateInvestmentInput, id: InstrumentId) -> CreateInvestmentInput {
        CreateInvestmentInput {
            instrument: Some(id),
            ..input
        }
    }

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

    #[tokio::test]
    async fn the_investment_follows_a_listed_instrument_of_its_class_and_currency() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let btc = fakes.catalog.list(AssetClass::Crypto, Currency::USD);

        let investment = invest(&fakes, following(crypto(user), btc)).await;

        assert_eq!(investment.instrument, Some(btc));
        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed, [investment]);
    }

    #[tokio::test]
    async fn a_link_that_does_not_hold_is_refused_and_nothing_is_created() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let in_pesos = fakes.catalog.list(AssetClass::Crypto, Currency::COP);
        let btc = fakes.catalog.list(AssetClass::Crypto, Currency::USD);
        let refused = [
            following(crypto(user), in_pesos),
            following(crypto(user), InstrumentId::generate()),
            following(cdt(user), btc),
        ];

        for input in refused {
            let created = fakes.create_investment().execute(input).await;
            assert_code(created, CapitalError::INSTRUMENT_NOT_LINKABLE);
        }

        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed, []);
    }

    #[tokio::test]
    async fn the_catalog_is_asked_only_for_an_instrument_given() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.catalog.outage.set(true);

        invest(&fakes, crypto(user)).await;
        let linked = following(crypto(user), InstrumentId::generate());
        assert_unavailable(fakes.create_investment().execute(linked).await);

        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed.len(), 1);
    }
}
