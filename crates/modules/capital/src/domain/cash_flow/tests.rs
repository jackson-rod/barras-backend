use barras_kernel::ExpenseCategory;
use time::macros::date;

use super::*;
use crate::domain::category::CategoryId;
use crate::domain::category_choice::DefaultCategory;
use crate::domain::exchange_rate::tests::pesos;
use crate::domain::figure::tests::{LARGEST, figure};
use crate::domain::income_category::IncomeCategory;

const TODAY: Date = date!(2026 - 12 - 17);
const EARLIER: Date = date!(2026 - 12 - 03);

const COP: Currency = Currency::COP;
const USD: Currency = Currency::USD;
const EUR: Currency = Currency::EUR;
const VES: Currency = Currency::VES;

const SALARY: CategoryChoice =
    CategoryChoice::Default(DefaultCategory::Income(IncomeCategory::Salary));
const GROCERIES: CategoryChoice =
    CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Groceries));
const DINING: CategoryChoice =
    CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Dining));

#[test]
fn a_week_runs_from_its_monday_to_its_sunday_across_months_and_years() {
    let of = |day| {
        let week = DaysInZone::of_week(day, TimeZone::DEFAULT);
        (week.first, week.last)
    };
    let week = (date!(2026 - 12 - 28), date!(2027 - 01 - 03));
    for day in [
        date!(2026 - 12 - 28),
        date!(2026 - 12 - 31),
        date!(2027 - 01 - 01),
        date!(2027 - 01 - 03),
    ] {
        assert_eq!(of(day), week, "{day}");
    }
    let next = (date!(2027 - 01 - 04), date!(2027 - 01 - 10));
    assert_eq!(of(date!(2027 - 01 - 04)), next);
    // The turn of a leap February.
    let leap = (date!(2028 - 02 - 28), date!(2028 - 03 - 05));
    assert_eq!(of(date!(2028 - 02 - 29)), leap);
}

fn sum(category: CategoryChoice, day: Date, currency: Currency, amount: &str) -> CategorySum {
    CategorySum {
        category,
        currency,
        day,
        amount: figure(amount),
    }
}

fn rate(day: Date, currency: Currency, text: &str) -> ExchangeRate {
    ExchangeRate {
        day,
        currency,
        pesos: pesos(text),
        attributions: vec![],
    }
}

fn flows(sums: &[CategorySum], rates: &[ExchangeRate]) -> CashFlows {
    CashFlows::of(TODAY, sums, rates).unwrap()
}

/// The currency of each flow, its income, its expenses and what is left.
fn totals(flows: &[CashFlow]) -> Vec<(Currency, String, String, String)> {
    let text = |figure: Figure| figure.amount().to_string();
    flows
        .iter()
        .map(|flow| {
            (
                flow.currency,
                text(flow.income),
                text(flow.expenses),
                text(flow.left),
            )
        })
        .collect()
}

fn total(
    currency: Currency,
    income: &str,
    expenses: &str,
    left: &str,
) -> (Currency, String, String, String) {
    (
        currency,
        income.to_owned(),
        expenses.to_owned(),
        left.to_owned(),
    )
}

#[test]
fn a_month_s_days_are_its_first_to_its_last() {
    let days = DaysInZone::of_month(Month::parse("2028-02").unwrap(), TimeZone::DEFAULT);
    let (first, last) = (date!(2028 - 02 - 01), date!(2028 - 02 - 29));
    assert_eq!((days.first, days.last), (first, last));
    assert_eq!(days.zone, TimeZone::DEFAULT);
}

#[test]
fn nothing_recorded_is_zeros_in_every_currency_with_a_rate_today() {
    let shown = flows(&[], &[rate(TODAY, USD, "4000"), rate(EARLIER, EUR, "5000")]);
    let zeros = |currency| total(currency, "0.00", "0.00", "0.00");
    assert_eq!(totals(&shown.converted), [zeros(COP), zeros(USD)]);
    assert_eq!(shown.unconverted, []);
}

#[test]
fn each_sum_converts_at_the_rate_of_its_day() {
    let sums = [
        sum(SALARY, EARLIER, USD, "10.00"),
        sum(GROCERIES, TODAY, USD, "15.00"),
    ];
    let shown = flows(
        &sums,
        &[rate(EARLIER, USD, "4000"), rate(TODAY, USD, "4100")],
    );
    assert_eq!(
        totals(&shown.converted),
        [
            total(COP, "40000.00", "61500.00", "-21500.00"),
            total(USD, "10.00", "15.00", "-5.00"),
        ]
    );
}

// 1.00 at 1.005 is 1.01 once rounded: three of them are 3.03, and their sum rounded once, 3.02.
#[test]
fn each_sum_is_rounded_once_and_every_figure_adds_up_to_the_cent_in_every_currency() {
    let own = CategoryChoice::Own {
        id: CategoryId::generate(),
        kind: TransactionKind::Expense,
    };
    let sums = [
        sum(GROCERIES, EARLIER, USD, "1.00"),
        sum(GROCERIES, TODAY, USD, "1.00"),
        sum(own, TODAY, USD, "1.00"),
        sum(DINING, TODAY, COP, "0.37"),
        sum(SALARY, TODAY, EUR, "7.77"),
    ];
    let rates = [
        rate(EARLIER, USD, "1.005"),
        rate(TODAY, USD, "1.005"),
        rate(EARLIER, EUR, "3.333333"),
        rate(TODAY, EUR, "3.333333"),
    ];
    let shown = flows(&sums, &rates).converted;

    assert_eq!(shown.len(), 3);
    let pesos = &shown[0];
    assert_eq!(pesos.currency, COP);
    assert_eq!(pesos.expenses, figure("3.40"));
    assert_eq!(
        pesos.by_category,
        [
            CategoryExpense {
                category: GROCERIES,
                amount: figure("2.02")
            },
            CategoryExpense {
                category: own,
                amount: figure("1.01")
            },
            CategoryExpense {
                category: DINING,
                amount: figure("0.37")
            },
        ]
    );
    for flow in &shown {
        let mut categories = flow.by_category.iter();
        let added = categories.try_fold(Figure::ZERO, |all, one| all.checked_add(one.amount));
        assert_eq!(added, Ok(flow.expenses), "{:?}", flow.currency);
        assert_eq!(flow.left.checked_add(flow.expenses), Ok(flow.income));
    }
}

#[test]
fn a_sum_without_a_rate_on_its_day_is_told_apart_in_its_currency_and_counted_nowhere() {
    let sums = [
        sum(GROCERIES, EARLIER, VES, "500.00"),
        sum(DINING, EARLIER, VES, "20.00"),
        sum(SALARY, EARLIER, VES, "100.00"),
        // By then it has one.
        sum(GROCERIES, TODAY, VES, "10.00"),
        sum(GROCERIES, EARLIER, COP, "1000.00"),
    ];
    let shown = flows(&sums, &[rate(TODAY, VES, "4")]);
    // The bolívar, without a rate for the pesos of the earlier day, is not shown short of them.
    assert_eq!(
        totals(&shown.converted),
        [total(COP, "0.00", "1040.00", "-1040.00")]
    );
    assert_eq!(
        totals(&shown.unconverted),
        [total(VES, "100.00", "520.00", "-420.00")]
    );
    assert_eq!(shown.unconverted[0].by_category[1].amount, figure("20.00"));
}

#[test]
fn a_currency_with_no_rate_for_what_does_not_count_is_shown() {
    let sums = [
        sum(GROCERIES, EARLIER, VES, "500.00"),
        sum(GROCERIES, TODAY, COP, "4000.00"),
    ];
    let shown = flows(&sums, &[rate(TODAY, USD, "4000")]);
    assert_eq!(
        totals(&shown.converted),
        [
            total(COP, "0.00", "4000.00", "-4000.00"),
            total(USD, "0.00", "1.00", "-1.00"),
        ]
    );
    assert_eq!(shown.unconverted.len(), 1);
}

#[test]
fn the_rates_are_credited_once_each() {
    const TRM: Attribution = Attribution {
        source: "The rates",
        text: "Rates of the source",
        link: "https://rates.example",
    };
    let owed = |day| ExchangeRate {
        attributions: vec![TRM],
        ..rate(day, USD, "4000")
    };
    assert_eq!(flows(&[], &[owed(TODAY), owed(EARLIER)]).sources, [TRM]);
}

#[test]
fn a_total_past_the_largest_figure_is_refused() {
    let sums = [
        sum(SALARY, TODAY, COP, LARGEST),
        sum(SALARY, EARLIER, COP, "0.01"),
    ];
    assert_eq!(CashFlows::of(TODAY, &sums, &[]), Err(FigureTooLarge));
}
