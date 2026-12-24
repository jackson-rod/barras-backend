use barras_kernel::{AppError as _, Currency, Plan};
use time::Duration;
use time::macros::{date, datetime};

use super::*;
use crate::application::tests::{
    assert_code, assert_unavailable, bank, cash, close, expense, income, open, spend,
};
use crate::domain::cash_flow::CashFlow;
use crate::domain::exchange_rate::ExchangeRate;
use crate::domain::exchange_rate::tests::pesos;
use crate::domain::figure::tests::{LARGEST, figure};
use crate::testing::Fakes;

/// Noon of 15 January 2027 in Bogotá.
const NOW: OffsetDateTime = datetime!(2027-01-15 17:00 UTC);

fn at(now: OffsetDateTime) -> Fakes {
    let fakes = Fakes::default();
    fakes.clock.set(now);
    fakes
}

fn month(text: &str) -> Month {
    Month::parse(text).unwrap()
}

async fn ask(
    fakes: &Fakes,
    user: UserId,
    text: &str,
    entitlements: Entitlements,
) -> Result<CashFlows, CapitalError> {
    let input = GetMonthInput {
        user,
        month: month(text),
        entitlements,
    };
    fakes.get_month().execute(input).await
}

/// The month in pesos, the first currency offered.
async fn in_pesos(fakes: &Fakes, user: UserId, text: &str) -> CashFlow {
    let pro = Entitlements::new(Plan::Pro, None);
    ask(fakes, user, text, pro).await.unwrap().converted[0].clone()
}

#[tokio::test]
async fn a_month_is_the_person_s_own_archived_accounts_included_and_no_one_else_s() {
    let fakes = at(NOW);
    let (ana, bea) = (UserId::generate(), UserId::generate());
    let account = open(&fakes, bank(ana, 0)).await.id;
    let archived = open(&fakes, bank(ana, 200)).await.id;
    let theirs = open(&fakes, bank(bea, 0)).await.id;
    let day = NOW - Duration::days(3);
    spend(&fakes, ana, income(account, 1_000, day)).await;
    spend(&fakes, ana, expense(account, 300, day)).await;
    spend(&fakes, ana, expense(archived, 200, day)).await;
    close(&fakes, ana, archived).await;
    spend(&fakes, bea, expense(theirs, 9_900, day)).await;

    let shown = in_pesos(&fakes, ana, "2027-01").await;
    assert_eq!(shown.currency, Currency::COP);
    let figures = (shown.income, shown.expenses, shown.left);
    assert_eq!(figures, (figure("10.00"), figure("5.00"), figure("5.00")));
}

#[tokio::test]
async fn the_last_night_of_december_is_of_the_month_of_the_person_s_zone_at_its_bogota_day_s_rate()
{
    let fakes = at(NOW);
    let user = UserId::generate();
    let wallet = open(&fakes, cash(user, 0)).await.id;
    for (day, rate) in [
        (date!(2026 - 12 - 31), "4000"),
        (date!(2027 - 01 - 01), "5000"),
    ] {
        fakes.rates.put(ExchangeRate {
            day,
            currency: Currency::USD,
            pesos: pesos(rate),
            attributions: vec![],
        });
    }
    // 23:30 of 31 December in Bogotá.
    spend(
        &fakes,
        user,
        expense(wallet, 100, datetime!(2027-01-01 04:30 UTC)),
    )
    .await;

    for (zone, december, january) in [
        (TimeZone::DEFAULT, "4000.00", "0.00"),
        (TimeZone::parse("UTC").unwrap(), "0.00", "4000.00"),
    ] {
        fakes.zones.set(user, zone);
        for (text, expected) in [("2026-12", december), ("2027-01", january)] {
            let shown = in_pesos(&fakes, user, text).await;
            assert_eq!(shown.expenses, figure(expected), "{text}");
        }
    }
}

#[tokio::test]
async fn the_current_month_the_one_before_and_those_to_come_are_everyone_s_and_older_ones_pro_s() {
    let fakes = at(NOW);
    let user = UserId::generate();
    let lite = Entitlements::lite();
    let pro = Entitlements::new(Plan::Pro, Some(NOW + Duration::SECOND));
    let ended = Entitlements::new(Plan::Pro, Some(NOW));
    for text in ["2026-12", "2027-01", "2027-02", "9999-12"] {
        for plan in [lite, pro, ended] {
            let shown = ask(&fakes, user, text, plan).await.unwrap();
            assert_eq!(shown.converted[0].left, figure("0.00"), "{text}");
        }
    }
    for text in ["2026-11", "2026-01", "0001-01"] {
        assert!(ask(&fakes, user, text, pro).await.is_ok(), "{text}");
        for plan in [lite, ended] {
            let refused = ask(&fakes, user, text, plan).await;
            assert_code(refused, CapitalError::PLAN_REQUIRED);
        }
    }
}

#[tokio::test]
async fn the_current_month_is_the_one_of_the_person_s_zone() {
    // 23:30 of 31 January in Bogotá, February in UTC.
    let fakes = at(datetime!(2027-02-01 04:30 UTC));
    let user = UserId::generate();
    let lite = Entitlements::lite();
    assert!(ask(&fakes, user, "2026-12", lite).await.is_ok());
    fakes.zones.set(user, TimeZone::parse("UTC").unwrap());
    let refused = ask(&fakes, user, "2026-12", lite).await;
    assert_code(refused, CapitalError::PLAN_REQUIRED);
}

#[tokio::test]
async fn it_is_unavailable_while_the_store_the_zones_or_the_rates_are_down() {
    let pro = Entitlements::new(Plan::Pro, None);
    let downs: [fn(&Fakes); 3] = [
        |fakes| fakes.transactions.outage.set(true),
        |fakes| fakes.zones.outage.set(true),
        |fakes| fakes.rates.outage.set(true),
    ];
    for down in downs {
        for plan in [Entitlements::lite(), pro] {
            let fakes = at(NOW);
            down(&fakes);
            assert_unavailable(ask(&fakes, UserId::generate(), "2027-01", plan).await);
        }
    }
}

#[test]
fn a_figure_past_what_is_computed_is_an_outage_that_names_no_money() {
    let too_large = figure(LARGEST).checked_add(figure("0.01")).unwrap_err();
    let error = CapitalError::too_large(too_large);
    assert_eq!(error.code(), CapitalError::UNAVAILABLE);
}
