//! What a person earned and spent over some days, in every currency (BAR-43 spec §3.5; BAR-44 plan
//! R8).

use barras_kernel::UserId;
use time::Date;

use crate::domain::cash_flow::{CashFlows, CategorySum, DaysInZone};
use crate::domain::errors::CapitalError;
use crate::ports::{CashFlowStore, ExchangeRates};

/// Adds up the person's income and expenses over `days`, whatever range they are. `today` is the
/// Bogotá day, whose rates say which currencies are shown.
pub(in crate::application) async fn cash_flows(
    store: &dyn CashFlowStore,
    rates: &dyn ExchangeRates,
    user: UserId,
    days: &DaysInZone,
    today: Date,
) -> Result<CashFlows, CapitalError> {
    let sums = store.sums(user, days).await?;
    let rates = rates.in_force(&rated_days(today, &sums)).await?;
    CashFlows::of(today, &sums, &rates).map_err(CapitalError::too_large)
}

/// The days whose rates `sums` need, each once, `today`'s first, so that the rates are asked for
/// once.
pub(in crate::application) fn rated_days<'a>(
    today: Date,
    sums: impl IntoIterator<Item = &'a CategorySum>,
) -> Vec<Date> {
    let mut days = vec![today];
    for sum in sums {
        if !days.contains(&sum.day) {
            days.push(sum.day);
        }
    }
    days
}

#[cfg(test)]
mod tests {
    use barras_kernel::TimeZone;
    use time::macros::{date, datetime};

    use super::*;
    use crate::application::tests::{bank, expense, open, spend};
    use crate::domain::figure::tests::figure;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_week_across_two_months_adds_up_its_seven_days_alone() {
        let fakes = Fakes::default();
        fakes.clock.set(datetime!(2027-01-15 17:00 UTC));
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        // In Bogotá: the last second before the week, its first, its last, and the one after.
        for (cents, at) in [
            (1_000, datetime!(2026-12-28 04:59:59 UTC)),
            (1, datetime!(2026-12-28 05:00 UTC)),
            (2, datetime!(2027-01-04 04:59:59 UTC)),
            (1_000, datetime!(2027-01-04 05:00 UTC)),
        ] {
            spend(&fakes, user, expense(account, cents, at)).await;
        }
        let week = DaysInZone {
            first: date!(2026 - 12 - 28),
            last: date!(2027 - 01 - 03),
            zone: TimeZone::DEFAULT,
        };

        let today = date!(2027 - 01 - 15);
        let flows = cash_flows(&*fakes.transactions, &*fakes.rates, user, &week, today).await;

        assert_eq!(flows.unwrap().converted[0].expenses, figure("0.03"));
    }
}
