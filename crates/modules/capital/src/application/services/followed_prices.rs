//! The prices that may value a person's investments, for Home and for the list of investments
//! (BAR-36 plan R8).

use std::collections::BTreeSet;

use time::Date;

use crate::domain::errors::CapitalError;
use crate::domain::investment::Investment;
use crate::domain::valuation::InstrumentPrice;
use crate::ports::MarketPrices;

/// The prices in force of the instruments that `investments` follow, each asked for once, with
/// their closes of `baselines`. When they follow none, nothing is asked for.
pub(in crate::application) async fn followed_prices(
    prices: &dyn MarketPrices,
    investments: impl Iterator<Item = &Investment>,
    baselines: &[Date],
) -> Result<Vec<InstrumentPrice>, CapitalError> {
    let followed: BTreeSet<_> = investments.filter_map(|held| held.instrument).collect();
    if followed.is_empty() {
        return Ok(Vec::new());
    }
    let followed: Vec<_> = followed.into_iter().collect();
    prices.in_force(&followed, baselines).await
}

#[cfg(test)]
mod tests {
    use barras_kernel::UserId;
    use time::macros::date;

    use super::*;
    use crate::application::tests::{cdt, coins, crypto, invest};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn each_instrument_is_asked_for_once_and_nothing_is_when_none_is_followed() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [bitcoin, ether] = [(); 2].map(|()| fakes.list_coin());
        let days = [date!(2026 - 12 - 21)];
        let mut held = vec![
            invest(&fakes, crypto(user)).await,
            invest(&fakes, cdt(user)).await,
        ];

        let none = followed_prices(&*fakes.prices, held.iter(), &days).await;

        assert_eq!(none.unwrap(), []);
        assert_eq!(fakes.prices.asked(), []);

        for instrument in [bitcoin, ether, bitcoin] {
            held.push(invest(&fakes, coins(user, instrument)).await);
        }
        followed_prices(&*fakes.prices, held.iter(), &days)
            .await
            .unwrap();
        // The ids are made in order, so the first listed is the first asked for.
        let asked = (vec![bitcoin, ether], days.to_vec());
        assert_eq!(fakes.prices.asked(), [asked]);
    }
}
