//! `GetMonth`: what a person earned and spent in a month, in every currency (BAR-43 spec §3.5;
//! BAR-44 plan R8, R9).

use std::sync::Arc;

use barras_kernel::{Clock, Entitlements, Feature, Month, TimeZone, UserId, bogota_date};
use time::OffsetDateTime;

use crate::application::services::cash_flows;
use crate::domain::cash_flow::{CashFlows, DaysInZone};
use crate::domain::errors::CapitalError;
use crate::ports::{CashFlowStore, ExchangeRates, PersonZone};

/// Whose month, which one, and what the person who asks may see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GetMonthInput {
    pub user: UserId,
    pub month: Month,
    pub entitlements: Entitlements,
}

/// Answers a month of the person's time zone. The current one there, the one before and those to
/// come are everyone's; an older one needs `FullHistory`, which is judged before any money is read.
pub struct GetMonth {
    pub flows: Arc<dyn CashFlowStore>,
    pub zones: Arc<dyn PersonZone>,
    pub rates: Arc<dyn ExchangeRates>,
    pub clock: Arc<dyn Clock>,
}

impl GetMonth {
    pub async fn execute(&self, input: GetMonthInput) -> Result<CashFlows, CapitalError> {
        // Read once, so that the plan and the month are judged at the same time.
        let now = self.clock.now();
        let zone = self.zones.of(input.user).await?;
        self.check_plan(&input, &zone, now).await?;
        let days = DaysInZone::of_month(input.month, zone);
        let today = bogota_date(now);
        cash_flows(&*self.flows, &*self.rates, input.user, &days, today).await
    }

    async fn check_plan(
        &self,
        input: &GetMonthInput,
        zone: &TimeZone,
        now: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        if input.entitlements.allows(Feature::FullHistory, now) {
            return Ok(());
        }
        let current = Month::of(self.flows.day_in(zone, now).await?);
        if input.month < current.previous() {
            return Err(CapitalError::PlanRequired);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
