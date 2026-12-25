//! `GetSpending`: what a person spent in the current month and the current week, which
//! their budgets are measured against (BAR-43 spec §3.6; BAR-45 plan R2, R3).

use std::sync::Arc;

use barras_kernel::{Clock, Month, UserId, bogota_date, both};
use time::Date;

use crate::application::services::rated_days;
use crate::domain::cash_flow::{CashFlows, CategorySum, DaysInZone};
use crate::domain::errors::CapitalError;
use crate::domain::transaction_kind::TransactionKind;
use crate::ports::{CashFlowStore, ExchangeRates, PersonZone};

/// The expenses of a period, with its first and last day in the person's time zone. Its flows count
/// no income.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodFlows {
    pub first: Date,
    pub last: Date,
    pub flows: CashFlows,
}

/// The current month and the current week, from Monday to Sunday.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spending {
    pub month: PeriodFlows,
    pub week: PeriodFlows,
}

/// Reads the person's zone and the clock once, so that the month and the week are those of one
/// moment, and asks for the rates of both once.
pub struct GetSpending {
    pub flows: Arc<dyn CashFlowStore>,
    pub zones: Arc<dyn PersonZone>,
    pub rates: Arc<dyn ExchangeRates>,
    pub clock: Arc<dyn Clock>,
}

impl GetSpending {
    pub async fn execute(&self, user: UserId) -> Result<Spending, CapitalError> {
        let now = self.clock.now();
        let zone = self.zones.of(user).await?;
        let day = self.flows.day_in(&zone, now).await?;
        let month = DaysInZone::of_month(Month::of(day), zone.clone());
        let week = DaysInZone::of_week(day, zone);
        // Two reads, rather than one that tells both apart: that one would split a sum at the
        // week's edges, and round it in other places than `GetMonth` does.
        let (of_month, of_week) =
            both(self.flows.sums(user, &month), self.flows.sums(user, &week)).await;
        let (of_month, of_week) = (expenses(of_month?), expenses(of_week?));

        let today = bogota_date(now);
        let dated = rated_days(today, of_month.iter().chain(&of_week));
        let rates = self.rates.in_force(&dated).await?;
        let shown = |days: DaysInZone, sums: &[CategorySum]| {
            let flows = CashFlows::of(today, sums, &rates).map_err(CapitalError::too_large)?;
            Ok::<_, CapitalError>(PeriodFlows {
                first: days.first,
                last: days.last,
                flows,
            })
        };
        Ok(Spending {
            month: shown(month, &of_month)?,
            week: shown(week, &of_week)?,
        })
    }
}

/// The expenses alone, before any rate is asked for: an income on a day without a rate would leave a
/// currency out of the whole period, and with it the budgets in that currency.
fn expenses(mut sums: Vec<CategorySum>) -> Vec<CategorySum> {
    sums.retain(|sum| sum.category.kind() == TransactionKind::Expense);
    sums
}

#[cfg(test)]
mod tests;
