//! `UpdateInvestment`: the name, the institution and the instrument of an investment (BAR-22 spec
//! §3.5, §3.18; BAR-33 plan R8).

use std::sync::Arc;

use barras_kernel::{Clock, Institution, InstrumentId, UserId};

use crate::domain::errors::CapitalError;
use crate::domain::investment::{Investment, InvestmentChange, InvestmentId};
use crate::domain::linking::LinkRequest;
use crate::domain::name::Name;
use crate::ports::{InstrumentCatalog, InvestmentStore};

/// The investment and what it is called now. Its class and its currency never change, and its
/// figures follow its movements, so the input has none of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInvestmentInput {
    pub user: UserId,
    pub id: InvestmentId,
    pub name: Name,
    pub institution: Institution,
    /// The instrument it is to follow, `None` for none: the link it held goes.
    pub instrument: Option<InstrumentId>,
}

/// Sets an active investment of the person's to what the input holds, and answers it. It asks
/// the catalog only for an instrument given, before the store's step, which weighs the link
/// against the one the investment holds there (`Investment::changed`).
pub struct UpdateInvestment {
    pub investments: Arc<dyn InvestmentStore>,
    pub catalog: Arc<dyn InstrumentCatalog>,
    pub clock: Arc<dyn Clock>,
}

impl UpdateInvestment {
    pub async fn execute(&self, input: UpdateInvestmentInput) -> Result<Investment, CapitalError> {
        let instrument = match input.instrument {
            Some(id) => Some(LinkRequest {
                id,
                listed: self.catalog.listed(id).await?,
            }),
            None => None,
        };
        let change = InvestmentChange {
            name: input.name,
            institution: input.institution,
            instrument,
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

    use barras_kernel::Currency;

    use crate::application::CreateInvestmentInput;
    use crate::application::tests::{
        ago, assert_code, assert_unavailable, buy, crypto, invest, name, out_of_reach, record,
    };
    use crate::domain::asset_class::AssetClass;
    use crate::testing::Fakes;

    fn change(user: UserId, id: InvestmentId) -> UpdateInvestmentInput {
        UpdateInvestmentInput {
            user,
            id,
            name: name("Bitcoin"),
            institution: Institution::Buda,
            instrument: None,
        }
    }

    /// The change, asking to follow the instrument of `instrument`.
    fn linking(user: UserId, id: InvestmentId, instrument: InstrumentId) -> UpdateInvestmentInput {
        UpdateInvestmentInput {
            instrument: Some(instrument),
            ..change(user, id)
        }
    }

    /// Opens Bitcoin in dollars, following a listed BTC-USD: the investment and the instrument.
    async fn linked(fakes: &Fakes, user: UserId) -> (Investment, InstrumentId) {
        let btc = fakes.catalog.list(AssetClass::Crypto, Currency::USD);
        let input = CreateInvestmentInput {
            instrument: Some(btc),
            ..crypto(user)
        };
        (invest(fakes, input).await, btc)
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

    #[tokio::test]
    async fn the_investment_follows_another_listed_instrument() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let (investment, _) = linked(&fakes, user).await;
        let eth = fakes.catalog.list(AssetClass::Crypto, Currency::USD);

        let updated = fakes
            .update_investment()
            .execute(linking(user, investment.id, eth))
            .await
            .unwrap();

        assert_eq!(updated.instrument, Some(eth));
    }

    #[tokio::test]
    async fn the_stored_link_is_kept_though_the_catalog_no_longer_lists_it() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let (investment, btc) = linked(&fakes, user).await;
        fakes.catalog.delist(btc);

        let updated = fakes
            .update_investment()
            .execute(linking(user, investment.id, btc))
            .await
            .unwrap();

        assert_eq!(
            (updated.name, updated.instrument),
            (name("Bitcoin"), Some(btc))
        );
    }

    #[tokio::test]
    async fn an_update_with_no_instrument_unlinks_the_investment() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let (investment, _) = linked(&fakes, user).await;

        let updated = fakes
            .update_investment()
            .execute(change(user, investment.id))
            .await
            .unwrap();

        assert_eq!(updated.instrument, None);
    }

    #[tokio::test]
    async fn a_link_that_does_not_hold_is_refused_and_nothing_changes() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let (investment, _) = linked(&fakes, user).await;
        let stocks = fakes.catalog.list(AssetClass::Stocks, Currency::USD);

        for instrument in [stocks, InstrumentId::generate()] {
            let input = linking(user, investment.id, instrument);
            let updated = fakes.update_investment().execute(input).await;
            assert_code(updated, CapitalError::INSTRUMENT_NOT_LINKABLE);
        }

        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed, [investment]);
    }

    #[tokio::test]
    async fn the_catalog_is_asked_only_for_an_instrument_given() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let (investment, btc) = linked(&fakes, user).await;
        fakes.catalog.outage.set(true);

        let relinked = linking(user, investment.id, btc);
        assert_unavailable(fakes.update_investment().execute(relinked).await);
        let listed = fakes.list_investments().execute(user).await.unwrap();
        assert_eq!(listed, std::slice::from_ref(&investment));

        let updated = fakes
            .update_investment()
            .execute(change(user, investment.id))
            .await;
        assert_eq!(updated.unwrap().instrument, None);
    }
}
