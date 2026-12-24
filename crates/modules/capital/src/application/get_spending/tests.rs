use barras_kernel::{Currency, Entitlements, TimeZone};
use time::OffsetDateTime;
use time::macros::{date, datetime};

use super::*;
use crate::application::GetMonthInput;
use crate::application::tests::{assert_unavailable, bank, cash, expense, income, open, spend};
use crate::domain::cash_flow::CashFlow;
use crate::domain::exchange_rate::ExchangeRate;
use crate::domain::exchange_rate::tests::pesos;
use crate::domain::figure::tests::figure;
use crate::testing::Fakes;

/// 23:30 of Thursday 31 December 2026 in Bogotá: January already in UTC.
const LAST_NIGHT: OffsetDateTime = datetime!(2027-01-01 04:30 UTC);

fn at(now: OffsetDateTime) -> Fakes {
    let fakes = Fakes::default();
    fakes.clock.set(now);
    fakes
}

fn days(period: &PeriodFlows) -> (Date, Date) {
    (period.first, period.last)
}

#[tokio::test]
async fn the_month_and_the_week_are_those_of_the_person_s_day() {
    let fakes = at(LAST_NIGHT);
    let user = UserId::generate();
    let week = (date!(2026 - 12 - 28), date!(2027 - 01 - 03));
    let december = (date!(2026 - 12 - 01), date!(2026 - 12 - 31));
    let january = (date!(2027 - 01 - 01), date!(2027 - 01 - 31));
    for (zone, month) in [("America/Bogota", december), ("UTC", january)] {
        fakes.zones.set(user, TimeZone::parse(zone).unwrap());
        let shown = fakes.get_spending().execute(user).await.unwrap();
        assert_eq!((days(&shown.month), days(&shown.week)), (month, week));
    }
}

#[tokio::test]
async fn a_week_across_two_years_counts_days_the_month_does_not_and_the_other_way_round() {
    let fakes = at(LAST_NIGHT);
    let (ana, bea) = (UserId::generate(), UserId::generate());
    let account = open(&fakes, bank(ana, 0)).await.id;
    let theirs = open(&fakes, bank(bea, 0)).await.id;
    // The expenses are written while the clock is past the week, since none is in the future.
    fakes.clock.set(datetime!(2027-01-15 17:00 UTC));
    for (cents, when) in [
        // The first of December, and the last second before the week.
        (1, datetime!(2026-12-01 05:00 UTC)),
        (10, datetime!(2026-12-28 04:59:59 UTC)),
        // The first of the week, the last night of the year, and the first of the next.
        (100, datetime!(2026-12-28 05:00 UTC)),
        (1_000, LAST_NIGHT),
        (10_000, datetime!(2027-01-01 05:00 UTC)),
        // The last of the week, and the first after it.
        (100_000, datetime!(2027-01-04 04:59:59 UTC)),
        (1_000_000, datetime!(2027-01-04 05:00 UTC)),
    ] {
        spend(&fakes, ana, expense(account, cents, when)).await;
    }
    spend(&fakes, ana, income(account, 77, LAST_NIGHT)).await;
    spend(&fakes, bea, expense(theirs, 9_900, LAST_NIGHT)).await;
    fakes.clock.set(LAST_NIGHT);

    let shown = fakes.get_spending().execute(ana).await.unwrap();

    let spent = |period: &PeriodFlows| period.flows.converted[0].expenses;
    assert_eq!(spent(&shown.month), figure("11.11"));
    assert_eq!(spent(&shown.week), figure("1111.00"));
}

#[tokio::test]
async fn the_month_is_to_the_cent_the_one_the_month_s_route_answers() {
    let fakes = at(datetime!(2027-01-15 17:00 UTC));
    let user = UserId::generate();
    let pesos_in = open(&fakes, bank(user, 0)).await.id;
    let dollars = open(&fakes, cash(user, 0)).await.id;
    for (day, rate) in [
        (date!(2026 - 12 - 27), "3999.37"),
        (date!(2026 - 12 - 30), "4001.13"),
        (date!(2026 - 12 - 31), "4011.77"),
        (date!(2027 - 01 - 01), "3987.91"),
    ] {
        fakes.rates.put(ExchangeRate {
            day,
            currency: Currency::USD,
            pesos: pesos(rate),
            attributions: vec![],
        });
    }
    // The first two are of one Bogotá day, on each side of UTC's first midnight of the week: were
    // the month added up from the week's parts, they would round apart.
    for (account, cents, when) in [
        (dollars, 101, datetime!(2026-12-27 23:59 UTC)),
        (dollars, 101, datetime!(2026-12-28 00:01 UTC)),
        (dollars, 101, datetime!(2026-12-28 12:00 UTC)),
        (dollars, 103, datetime!(2026-12-30 12:00 UTC)),
        (pesos_in, 555, datetime!(2026-12-31 12:00 UTC)),
        (dollars, 107, datetime!(2027-01-01 12:00 UTC)),
    ] {
        spend(&fakes, user, expense(account, cents, when)).await;
    }
    spend(
        &fakes,
        user,
        income(dollars, 109, datetime!(2026-12-30 12:00 UTC)),
    )
    .await;
    fakes.clock.set(datetime!(2026-12-31 17:00 UTC));
    for zone in ["America/Bogota", "UTC"] {
        fakes.zones.set(user, TimeZone::parse(zone).unwrap());
        let shown = fakes.get_spending().execute(user).await.unwrap();
        let input = GetMonthInput {
            user,
            month: Month::of(shown.month.first),
            entitlements: Entitlements::lite(),
        };
        let month = fakes.get_month().execute(input).await.unwrap();
        let spent = |flows: &[CashFlow]| -> Vec<_> {
            let of = |flow: &CashFlow| (flow.currency, flow.expenses, flow.by_category.clone());
            flows.iter().map(of).collect()
        };
        let flows = &shown.month.flows;
        assert_eq!(spent(&flows.converted), spent(&month.converted), "{zone}");
        assert_eq!(
            spent(&flows.unconverted),
            spent(&month.unconverted),
            "{zone}"
        );
    }
}

#[tokio::test]
async fn an_income_on_a_day_without_a_rate_takes_no_currency_from_the_expenses() {
    let fakes = at(datetime!(2026-12-24 17:00 UTC));
    let user = UserId::generate();
    let pesos_in = open(&fakes, bank(user, 0)).await.id;
    let dollars = open(&fakes, cash(user, 0)).await.id;
    fakes.rates.put(ExchangeRate {
        day: date!(2026 - 12 - 02),
        currency: Currency::USD,
        pesos: pesos("4000"),
        attributions: vec![],
    });
    let salary = income(pesos_in, 100_000, datetime!(2026-12-01 17:00 UTC));
    spend(&fakes, user, salary).await;
    let lunch = expense(dollars, 300, datetime!(2026-12-10 17:00 UTC));
    spend(&fakes, user, lunch).await;

    let shown = fakes.get_spending().execute(user).await.unwrap();

    let spent = shown.month.flows.converted.iter();
    let spent: Vec<_> = spent.map(|flow| (flow.currency, flow.expenses)).collect();
    let expected = [
        (Currency::COP, figure("12000.00")),
        (Currency::USD, figure("3.00")),
    ];
    assert_eq!(spent, expected);
}

#[tokio::test]
async fn it_is_unavailable_while_the_store_the_zones_or_the_rates_are_down() {
    let downs: [fn(&Fakes); 3] = [
        |fakes| fakes.transactions.outage.set(true),
        |fakes| fakes.zones.outage.set(true),
        |fakes| fakes.rates.outage.set(true),
    ];
    for down in downs {
        let fakes = at(LAST_NIGHT);
        down(&fakes);
        assert_unavailable(fakes.get_spending().execute(UserId::generate()).await);
    }
}
