//! `GetPlaceCurrencies`: the currency of some of a person's accounts and investments, for a reader
//! that needs no more (BAR-51 plan R5).

use std::sync::Arc;

use barras_kernel::{Currency, UserId};

use crate::application::services::kept_places;
use crate::domain::errors::CapitalError;
use crate::domain::place::PlaceId;
use crate::ports::{AccountStore, InvestmentStore};

/// Reads the places as `GetPlaces` does, but no price, so that it answers while they are down.
pub struct GetPlaceCurrencies {
    pub accounts: Arc<dyn AccountStore>,
    pub investments: Arc<dyn InvestmentStore>,
}

impl GetPlaceCurrencies {
    pub async fn execute(
        &self,
        user: UserId,
        ids: &[PlaceId],
    ) -> Result<Vec<(PlaceId, Currency)>, CapitalError> {
        let (accounts, investments) =
            kept_places(&*self.accounts, &*self.investments, user, ids).await?;
        let accounts = accounts.iter().map(|kept| {
            let account = &kept.record;
            (PlaceId::Account(account.id), account.currency)
        });
        let investments = investments.iter().map(|kept| {
            let investment = &kept.record;
            (PlaceId::Investment(investment.id), investment.currency)
        });
        Ok(accounts.chain(investments).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{assert_unavailable, bank, coins, invest, open};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn it_answers_while_the_prices_are_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = PlaceId::Account(open(&fakes, bank(user, 1)).await.id);
        let followed = invest(&fakes, coins(user, fakes.list_coin())).await.id;
        let followed = PlaceId::Investment(followed);
        fakes.prices.outage.set(true);
        let get = fakes.get_place_currencies();
        let found = get.execute(user, &[account, followed]).await.unwrap();
        assert_eq!(found, [(account, Currency::COP), (followed, Currency::USD)]);
        let another = get.execute(UserId::generate(), &[account, followed]).await;
        assert_eq!(another.unwrap(), []);
        fakes.accounts.outage.set(true);
        assert_unavailable(get.execute(user, &[account]).await);
    }
}
