//! `GetPlaces`: some of a person's accounts and investments as they are now, for the module that
//! says what money is in them (BAR-50 spec §3.8; BAR-51 plan R5).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::application::services::{followed_prices, kept_places};
use crate::domain::errors::CapitalError;
use crate::domain::place::{Place, PlaceId};
use crate::ports::{AccountStore, InvestmentStore, MarketPrices};

/// Reads those of the ids that are the person's, archived or not, in any order; an id that is not
/// theirs is left out. It takes one query for the accounts, one for the investments and one for the
/// prices of the instruments these follow, and none of the three when it has nothing to ask.
pub struct GetPlaces {
    pub accounts: Arc<dyn AccountStore>,
    pub investments: Arc<dyn InvestmentStore>,
    pub prices: Arc<dyn MarketPrices>,
}

impl GetPlaces {
    pub async fn execute(&self, user: UserId, ids: &[PlaceId]) -> Result<Vec<Place>, CapitalError> {
        let (accounts, investments) =
            kept_places(&*self.accounts, &*self.investments, user, ids).await?;
        let held = investments.iter().map(|kept| &kept.record);
        let prices = followed_prices(&*self.prices, held, &[]).await?;
        let investments = investments
            .iter()
            .map(|kept| Place::of_investment(kept, &prices));
        let accounts = accounts.iter().map(Place::of_account);
        Ok(accounts.chain(investments).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::{
        accounts_out_of_reach, ago, assert_unavailable, bank, buy, coins, crypto, invest, open,
        out_of_reach, record,
    };
    use crate::domain::figure::Figure;
    use crate::domain::figure::tests::figure;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn an_investment_is_worth_its_market_price_in_force_or_what_was_entered() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let coin = fakes.list_coin();
        let followed = invest(&fakes, coins(user, coin)).await.id;
        let plain = invest(&fakes, crypto(user)).await.id;
        for id in [followed, plain] {
            record(&fakes, user, id, buy("2", "10", ago(1))).await;
        }
        let account = open(&fakes, bank(user, 500)).await.id;
        let get = fakes.get_places();
        let ids = [
            PlaceId::Account(account),
            PlaceId::Investment(followed),
            PlaceId::Investment(plain),
        ];

        // The quote is not in force yet.
        let mut held = holdings(&get, user, &ids).await;
        assert_eq!(held, [figure("5.00"), figure("20.00"), figure("20.00")]);
        assert_eq!(fakes.prices.asked(), [(vec![coin], vec![])]);

        fakes.prices.quote(coin, "15", ago(0));
        held = holdings(&get, user, &ids).await;
        assert_eq!(held, [figure("5.00"), figure("30.00"), figure("20.00")]);
    }

    /// What each of `ids` holds, in their order.
    async fn holdings(get: &GetPlaces, user: UserId, ids: &[PlaceId]) -> Vec<Figure> {
        let places = get.execute(user, ids).await.unwrap();
        assert_eq!(places.len(), ids.len());
        let held = |id| places.iter().find(|place| place.id == id).unwrap().holds;
        ids.iter().map(|id| held(*id)).collect()
    }

    #[tokio::test]
    async fn no_price_is_asked_for_when_no_investment_follows_an_instrument() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = PlaceId::Account(open(&fakes, bank(user, 1)).await.id);
        let plain = PlaceId::Investment(invest(&fakes, crypto(user)).await.id);
        fakes.prices.outage.set(true);
        let places = fakes.get_places().execute(user, &[account, plain]).await;
        assert_eq!(places.unwrap().len(), 2);
        assert_eq!(fakes.prices.asked(), []);

        let followed = invest(&fakes, coins(user, fakes.list_coin())).await.id;
        let followed = [PlaceId::Investment(followed)];
        assert_unavailable(fakes.get_places().execute(user, &followed).await);
    }

    #[tokio::test]
    async fn an_archived_one_is_answered_as_archived_and_another_person_s_is_left_out() {
        let fakes = Fakes::default();
        let get = fakes.get_places();
        let [another, kept, unknown] = accounts_out_of_reach(&fakes).await;
        for ((user, id), expected) in [(another, vec![]), (kept, vec![true]), (unknown, vec![])] {
            assert_eq!(archived(&get, user, PlaceId::Account(id)).await, expected);
        }
        let [another, kept, unknown] = out_of_reach(&fakes).await;
        for ((user, id), expected) in [(another, vec![]), (kept, vec![true]), (unknown, vec![])] {
            assert_eq!(
                archived(&get, user, PlaceId::Investment(id)).await,
                expected
            );
        }
    }

    /// Whether each place answered for the id is archived.
    async fn archived(get: &GetPlaces, user: UserId, id: PlaceId) -> Vec<bool> {
        let places = get.execute(user, &[id]).await.unwrap();
        places.iter().map(|place| place.is_archived).collect()
    }
}
