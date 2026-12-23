//! `GetDashboard`: everything Home shows of a person's capital, in one read (BAR-22 spec §3.11;
//! BAR-36 plan R8).

use std::sync::Arc;

use barras_kernel::{Clock, UserId, bogota_date, both};

use crate::application::services::followed_prices;
use crate::domain::dashboard::Dashboard;
use crate::domain::errors::CapitalError;
use crate::domain::figure::FigureTooLarge;
use crate::domain::periods::Periods;
use crate::ports::{DashboardStore, ExchangeRates, MarketPrices};

/// Answers what a person holds today in every offered currency with a rate, how much it changed
/// in a day, a week and a month, and their latest activity.
pub struct GetDashboard {
    pub store: Arc<dyn DashboardStore>,
    pub prices: Arc<dyn MarketPrices>,
    pub rates: Arc<dyn ExchangeRates>,
    pub clock: Arc<dyn Clock>,
}

impl GetDashboard {
    pub async fn execute(&self, user: UserId) -> Result<Dashboard, CapitalError> {
        // Read once, so that no part of the answer is of another day.
        let today = bogota_date(self.clock.now());
        let baselines = Periods::before(today);
        let Periods {
            one_day,
            seven_days,
            thirty_days,
        } = baselines;
        let days = [today, one_day, seven_days, thirty_days];
        // The prices are of what is stored, so they are read after it, beside the rates.
        let valued = async {
            let stored = self.store.read(user, baselines).await?;
            let held = stored.investments.iter().map(|priced| &priced.investment);
            let prices = followed_prices(&*self.prices, held, &days[1..]).await?;
            Ok::<_, CapitalError>((stored, prices))
        };
        let (valued, rates) = both(valued, self.rates.in_force(&days)).await;
        let (stored, prices) = valued?;
        Dashboard::of(today, baselines, stored, &prices, &rates?).map_err(too_large)
    }
}

/// Money past what the figures hold, which no person's reaches: the person's input is not to
/// blame, so it is an outage and its cause goes to the log (BAR-26 plan R1).
fn too_large(error: FigureTooLarge) -> CapitalError {
    CapitalError::Unavailable(Box::new(error))
}

#[cfg(test)]
mod tests;
