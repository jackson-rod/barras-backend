//! `ListInvestments`: the investments of the signed-in person (BAR-22 spec §3.5, §3.18), each at
//! its market price when it has one in force (ADR-0049).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::application::services::followed_prices;
use crate::domain::errors::CapitalError;
use crate::domain::valuation::{Valuation, ValuedInvestment};
use crate::ports::{InvestmentStore, MarketPrices};

/// Reads the person's active investments, oldest first, in one query: at most `INVESTMENT_LIMIT`,
/// so with no cursor. Then, in another, the prices of the instruments they follow, if any.
pub struct ListInvestments {
    pub investments: Arc<dyn InvestmentStore>,
    pub prices: Arc<dyn MarketPrices>,
}

impl ListInvestments {
    pub async fn execute(&self, user: UserId) -> Result<Vec<ValuedInvestment>, CapitalError> {
        let investments = self.investments.list(user).await?;
        // The list shows no change, so no baseline day is asked for.
        let prices = followed_prices(&*self.prices, investments.iter(), &[]).await?;
        let valued = investments.into_iter().map(|investment| ValuedInvestment {
            valuation: Valuation::of(&investment, &prices),
            investment,
        });
        Ok(valued.collect())
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::ArchiveInvestmentInput;
    use crate::application::tests::{
        ago, assert_unavailable, buy, cdt, coins, crypto, invest, money, record,
    };
    use crate::domain::investment::{Investment, InvestmentId};
    use crate::domain::movement_kind::MovementKind;
    use crate::testing::Fakes;

    /// The investment at its stored value.
    fn entered(investment: Investment) -> ValuedInvestment {
        ValuedInvestment {
            investment,
            valuation: Valuation::Entered,
        }
    }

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

        assert_eq!(investments, [oldest, newest].map(entered));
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

        let listed: Vec<InvestmentId> = investments
            .iter()
            .map(|listed| listed.investment.id)
            .collect();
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

    #[tokio::test]
    async fn one_that_follows_a_quoted_instrument_is_worth_its_market_price_and_the_rest_as_stored()
    {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [quoted, unquoted] = [(); 2].map(|()| fakes.list_coin());
        let quote_at = ago(3);
        fakes.prices.quote(quoted, "100.25", quote_at);
        for input in [coins(user, quoted), coins(user, unquoted), crypto(user)] {
            let id = invest(&fakes, input).await.id;
            record(&fakes, user, id, buy("2", "7", ago(1))).await;
        }
        let deposit = invest(&fakes, cdt(user)).await.id;
        let paid = money(MovementKind::Deposit, "14", ago(1));
        record(&fakes, user, deposit, paid).await;

        let investments = fakes.list_investments().execute(user).await.unwrap();

        // What is stored stays beside the market's value.
        assert!(
            investments
                .iter()
                .all(|valued| valued.investment.value.amount().to_string() == "14.00")
        );
        let valuations: Vec<_> = investments
            .iter()
            .map(|valued| match valued.valuation {
                Valuation::Market { value, quote_at } => {
                    Some((value.amount().to_string(), quote_at))
                }
                Valuation::Entered => None,
            })
            .collect();
        let market = Some(("200.50".to_owned(), quote_at));
        assert_eq!(valuations, [market, None, None, None]);
    }

    // An archived investment is not listed, so what it follows is not asked for either.
    #[tokio::test]
    async fn the_prices_are_asked_for_only_when_a_listed_investment_follows_an_instrument() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        invest(&fakes, crypto(user)).await;
        let archived = invest(&fakes, coins(user, fakes.list_coin())).await.id;
        let archive = ArchiveInvestmentInput { user, id: archived };
        fakes.archive_investment().execute(archive).await.unwrap();
        fakes.prices.outage.set(true);

        assert!(fakes.list_investments().execute(user).await.is_ok());

        invest(&fakes, coins(user, fakes.list_coin())).await;
        assert_unavailable(fakes.list_investments().execute(user).await);
    }
}
