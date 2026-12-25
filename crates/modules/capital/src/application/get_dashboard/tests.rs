use std::error::Error;
use std::sync::Arc;

use async_trait::async_trait;
use barras_kernel::{AppError, Currency, InstrumentId, UserId};
use rust_decimal::Decimal;
use time::macros::{date, datetime};
use time::{Date, Duration, OffsetDateTime};

use crate::application::tests::{
    assert_unavailable, balance, bank, buy, cash, cdt, coins, crypto, expense, income, invest,
    money, name, open, price_update, record, sell, spend, transfer, transferred,
};
use crate::application::{
    ArchiveAccountInput, ArchiveInvestmentInput, CreateAccountInput, CreateInvestmentInput,
    GetDashboard,
};
use crate::domain::account::Account;
use crate::domain::activity::{Activity, TransactionActivity, TransferActivity};
use crate::domain::asset_class::AssetClass;
use crate::domain::capital_figure::Measured;
use crate::domain::dashboard::Dashboard;
use crate::domain::dashboard_holding::HoldingId;
use crate::domain::errors::CapitalError;
use crate::domain::exchange_rate::tests::pesos;
use crate::domain::exchange_rate::{Attribution, ExchangeRate};
use crate::domain::figure::FigureTooLarge;
use crate::domain::investment::Investment;
use crate::domain::movement_kind::MovementKind;
use crate::domain::periods::Periods;
use crate::domain::transfer::Transferred;
use crate::ports::ExchangeRates;
use crate::testing::{FAKE_MARKET_SOURCE, Fakes, SnapshotRow};

const COP: Currency = Currency::COP;
const USD: Currency = Currency::USD;
const EUR: Currency = Currency::EUR;
const VES: Currency = Currency::VES;

const TODAY: Date = date!(2026 - 12 - 17);

const TRM: Attribution = Attribution {
    source: "trm",
    text: "The TRM",
    link: "https://trm.example",
};

const PAIRS: Attribution = Attribution {
    source: "pairs",
    text: "The pairs",
    link: "https://pairs.example",
};

/// The fakes at noon of `TODAY` in Bogotá.
fn at_noon() -> Fakes {
    let fakes = Fakes::default();
    fakes.clock.set(noon(0));
    fakes
}

/// Noon in Bogotá, so many days ago.
fn noon(days_ago: i64) -> OffsetDateTime {
    datetime!(2026-12-17 17:00 UTC) - Duration::days(days_ago)
}

fn days_ago(days: i64) -> Date {
    TODAY - Duration::days(days)
}

/// Puts in force, from so many days ago, how many pesos the currency is worth.
fn rate(fakes: &Fakes, currency: Currency, from: i64, worth: &str) {
    let attributions = if currency == USD {
        vec![TRM]
    } else {
        vec![TRM, PAIRS]
    };
    fakes.rates.put(ExchangeRate {
        day: days_ago(from),
        currency,
        pesos: pesos(worth),
        attributions,
    });
}

/// What the person held of the class in the currency at the end of that day.
fn held(
    fakes: &Fakes,
    user: UserId,
    days: i64,
    (class, currency, amount): (AssetClass, Currency, &str),
) {
    fakes.snapshots.put(SnapshotRow {
        user,
        day: days_ago(days),
        class,
        currency,
        amount: amount.parse::<Decimal>().unwrap(),
    });
}

async fn dashboard(fakes: &Fakes, user: UserId) -> Dashboard {
    fakes.get_dashboard().execute(user).await.unwrap()
}

/// A figure, then its change over each period with its percent; `-` stands for what is missing.
fn written(figure: &Measured) -> String {
    let change = figure.change.map(|change| match change {
        Some(change) => {
            let percent = change.percent.map(|percent| percent.decimal().to_string());
            let percent = percent.unwrap_or_else(|| "-".to_owned());
            format!("{} ({percent})", change.amount.amount())
        }
        None => "-".to_owned(),
    });
    let Periods {
        one_day,
        seven_days,
        thirty_days,
    } = change;
    let value = figure.value.amount();
    format!("{value}, {one_day}, {seven_days}, {thirty_days}")
}

fn totals(dashboard: &Dashboard) -> Vec<(Currency, String)> {
    let capitals = dashboard.blocks.iter().map(|block| &block.capital);
    capitals
        .map(|capital| (capital.currency, written(&capital.total)))
        .collect()
}

fn classes(dashboard: &Dashboard, currency: Currency) -> Vec<(AssetClass, String)> {
    let mut blocks = dashboard.blocks.iter();
    let block = blocks.find(|block| block.capital.currency == currency);
    let classes = block.unwrap().capital.classes.iter();
    classes
        .map(|class| (class.class, written(&class.figure)))
        .collect()
}

/// Each holding's value in the currency, in their order.
fn parts(dashboard: &Dashboard, currency: Currency) -> Vec<(HoldingId, Option<String>)> {
    let mut blocks = dashboard.blocks.iter();
    let block = blocks.find(|block| block.capital.currency == currency);
    let holdings = block.unwrap().holdings.iter();
    holdings
        .map(|part| (part.id, part.value.map(|value| value.amount().to_string())))
        .collect()
}

fn some(text: &str) -> Option<String> {
    Some(text.to_owned())
}

fn line(currency: Currency, text: &str) -> (Currency, String) {
    (currency, text.to_owned())
}

/// Stocks at Trii, in pesos.
fn stocks(user: UserId) -> CreateInvestmentInput {
    CreateInvestmentInput {
        name: name("ECOPETROL"),
        class: AssetClass::Stocks,
        ..cdt(user)
    }
}

#[tokio::test]
async fn a_person_with_nothing_gets_zeros_no_change_and_empty_lists() {
    let fakes = at_noon();
    rate(&fakes, USD, 40, "4000");
    // Another person's money shows in none of it.
    let another = UserId::generate();
    open(&fakes, bank(another, 500)).await;
    held(&fakes, another, 1, (AssetClass::Bank, COP, "5.00"));

    let home = dashboard(&fakes, UserId::generate()).await;
    assert_eq!(home.day, TODAY);
    let zero = "0.00, -, -, -";
    assert_eq!(totals(&home), [line(COP, zero), line(USD, zero)]);
    for currency in [COP, USD] {
        assert_eq!(
            classes(&home, currency),
            [AssetClass::Crypto, AssetClass::Stocks, AssetClass::Bank]
                .map(|class| (class, zero.to_owned()))
        );
        assert_eq!(parts(&home, currency), []);
    }
    let counts = home.classes.iter();
    assert!(
        counts
            .map(|count| count.investments + count.accounts)
            .eq([0, 0, 0])
    );
    assert_eq!(
        (home.unconverted, home.holdings, home.activity),
        (vec![], vec![], vec![])
    );
}

#[tokio::test]
async fn the_classes_hold_every_holding_and_add_up_to_the_total() {
    let fakes = at_noon();
    let user = UserId::generate();
    rate(&fakes, USD, 0, "3");
    let savings = open(&fakes, bank(user, 100)).await;
    let wallet = open(&fakes, cash(user, 1)).await;
    let deposit = invest(&fakes, cdt(user)).await;
    record(
        &fakes,
        user,
        deposit.id,
        money(MovementKind::Deposit, "1", noon(2)),
    )
    .await;
    let shares = invest(&fakes, stocks(user)).await;
    record(&fakes, user, shares.id, buy("1", "1", noon(2))).await;
    let bitcoin = invest(&fakes, crypto(user)).await;
    record(&fakes, user, bitcoin.id, buy("0.5", "0.5", noon(2))).await;

    let home = dashboard(&fakes, user).await;
    // A peso is a third of a dollar. The two pesos of `bank` are summed first, so they are worth
    // 0.67 and not 0.66, and the total is the sum of what is shown.
    assert_eq!(
        classes(&home, USD),
        [
            (AssetClass::Crypto, "0.25, -, -, -".to_owned()),
            (AssetClass::Stocks, "0.33, -, -, -".to_owned()),
            (AssetClass::Bank, "0.68, -, -, -".to_owned()),
        ]
    );
    assert_eq!(
        totals(&home),
        [line(COP, "3.78, -, -, -"), line(USD, "1.26, -, -, -")]
    );
    // By class, then by value in pesos; the two that tie, by id.
    assert_eq!(
        parts(&home, COP),
        [
            (HoldingId::Investment(bitcoin.id), some("0.75")),
            (HoldingId::Investment(shares.id), some("1.00")),
            (HoldingId::Account(savings.id), some("1.00")),
            (HoldingId::Investment(deposit.id), some("1.00")),
            (HoldingId::Account(wallet.id), some("0.03")),
        ]
    );
    let counts = home.classes.iter();
    assert!(
        counts
            .map(|count| (count.investments, count.accounts))
            .eq([(1, 0), (1, 0), (1, 2)])
    );
    let savings = &home.holdings[2];
    assert_eq!((savings.quantity, savings.change), (None, None));
    assert_eq!(savings.class, AssetClass::Bank);
    let bitcoin = home.holdings[0].quantity.unwrap();
    assert_eq!(bitcoin.decimal().to_string(), "0.5");
}

#[tokio::test]
async fn each_period_compares_with_its_own_day_at_that_days_rates() {
    let fakes = at_noon();
    let user = UserId::generate();
    for (from, worth) in [(30, "4000"), (7, "4100"), (1, "3900"), (0, "4000")] {
        rate(&fakes, USD, from, worth);
    }
    open(&fakes, bank(user, 100_000_000)).await;
    let bitcoin = invest(&fakes, crypto(user)).await;
    record(&fakes, user, bitcoin.id, buy("2", "100", noon(3))).await;
    held(&fakes, user, 1, (AssetClass::Bank, COP, "900000.00"));
    held(&fakes, user, 1, (AssetClass::Crypto, USD, "190.00"));
    // No crypto that day: it counts as 0.
    held(&fakes, user, 7, (AssetClass::Bank, COP, "1000000.00"));
    // All that was held was worth 0, which nothing is a percent of.
    held(&fakes, user, 30, (AssetClass::Bank, COP, "0.00"));
    // A day no period asks for.
    held(&fakes, user, 2, (AssetClass::Bank, COP, "77.00"));

    let home = dashboard(&fakes, user).await;
    assert_eq!(
        totals(&home),
        [
            line(
                COP,
                "1800000.00, 159000.00 (9.69), 800000.00 (80.00), 1800000.00 (-)"
            ),
            line(USD, "450.00, 29.23 (6.95), 206.10 (84.50), 450.00 (-)"),
        ]
    );
    assert_eq!(
        classes(&home, COP),
        [
            (
                AssetClass::Crypto,
                "800000.00, 59000.00 (7.96), 800000.00 (-), 800000.00 (-)".to_owned()
            ),
            (
                AssetClass::Stocks,
                "0.00, 0.00 (-), 0.00 (-), 0.00 (-)".to_owned()
            ),
            (
                AssetClass::Bank,
                "1000000.00, 100000.00 (11.11), 0.00 (0.00), 1000000.00 (-)".to_owned()
            ),
        ]
    );
}

#[tokio::test]
async fn the_day_is_bogotas_after_midnight_in_utc() {
    let fakes = Fakes::default();
    // Ten at night of `TODAY` in Bogotá.
    fakes.clock.set(datetime!(2026-12-18 03:00 UTC));
    let user = UserId::generate();
    open(&fakes, bank(user, 300)).await;
    held(&fakes, user, 1, (AssetClass::Bank, COP, "2.00"));

    let home = dashboard(&fakes, user).await;
    assert_eq!(home.day, TODAY);
    assert_eq!(totals(&home), [line(COP, "3.00, 1.00 (50.00), -, -")]);
}

// The peso account owes 8.00 and the others hold 3.00 and a dollar of 4.00, so the person is at
// -1.00; a day ago they were at -2.00, and seven days ago at 1.00.
#[tokio::test]
async fn a_person_below_zero_sees_it_in_every_figure_and_no_percent_of_less_than_nothing() {
    let fakes = at_noon();
    let user = UserId::generate();
    rate(&fakes, USD, 40, "4");
    let overdrawn = open(&fakes, bank(user, 0)).await.id;
    let opening = Some(balance(100));
    fakes.accounts.hold(overdrawn, opening, balance(-800));
    let kept = open(&fakes, bank(user, 300)).await.id;
    let dollar = open(&fakes, cash(user, 100)).await.id;
    let unrated = open(&fakes, bolivares(user, 0)).await.id;
    fakes.accounts.hold(unrated, opening, balance(-500));
    held(&fakes, user, 1, (AssetClass::Bank, COP, "-2.00"));
    held(&fakes, user, 7, (AssetClass::Bank, COP, "1.00"));

    let home = dashboard(&fakes, user).await;

    let in_pesos = "-1.00, 1.00 (-), -2.00 (-200.00), -";
    let in_dollars = "-0.25, 0.25 (-), -0.50 (-200.00), -";
    assert_eq!(totals(&home), [line(COP, in_pesos), line(USD, in_dollars)]);
    let zero = "0.00, 0.00 (-), 0.00 (-), -".to_owned();
    assert_eq!(
        classes(&home, COP),
        [
            (AssetClass::Crypto, zero.clone()),
            (AssetClass::Stocks, zero),
            (AssetClass::Bank, in_pesos.to_owned())
        ]
    );
    assert_eq!(
        parts(&home, COP),
        [
            (HoldingId::Account(dollar), some("4.00")),
            (HoldingId::Account(kept), some("3.00")),
            (HoldingId::Account(overdrawn), some("-8.00")),
            (HoldingId::Account(unrated), None)
        ]
    );
    assert_eq!(home.unconverted[0].amount.amount().to_string(), "-5.00");
}

#[tokio::test]
async fn a_day_without_a_snapshot_has_no_change() {
    let fakes = at_noon();
    let user = UserId::generate();
    open(&fakes, bank(user, 300)).await;
    held(&fakes, user, 7, (AssetClass::Bank, COP, "2.00"));

    let home = dashboard(&fakes, user).await;
    assert_eq!(totals(&home), [line(COP, "3.00, -, 1.00 (50.00), -")]);
}

/// An account in bolívares, holding `cents`.
fn bolivares(user: UserId, cents: i64) -> CreateAccountInput {
    CreateAccountInput {
        currency: VES,
        balance: balance(cents),
        ..cash(user, 0)
    }
}

#[tokio::test]
async fn money_without_a_rate_today_is_told_apart_and_counted_nowhere() {
    let fakes = at_noon();
    let user = UserId::generate();
    let savings = open(&fakes, bank(user, 100_000_000)).await;
    let wallet = open(&fakes, bolivares(user, 50_000)).await;
    held(&fakes, user, 1, (AssetClass::Bank, COP, "1000000.00"));
    held(&fakes, user, 1, (AssetClass::Bank, VES, "900.00"));

    let home = dashboard(&fakes, user).await;
    let unconverted = home.unconverted.iter();
    let unconverted: Vec<_> = unconverted
        .map(|sum| (sum.currency, sum.amount.amount().to_string()))
        .collect();
    assert_eq!(unconverted, [line(VES, "500.00")]);
    assert_eq!(totals(&home), [line(COP, "1000000.00, 0.00 (0.00), -, -")]);
    assert_eq!(
        parts(&home, COP),
        [
            (HoldingId::Account(savings.id), some("1000000.00")),
            (HoldingId::Account(wallet.id), None),
        ]
    );
}

#[tokio::test]
async fn money_without_a_rate_on_a_baseline_day_leaves_that_period_without_change() {
    let fakes = at_noon();
    let user = UserId::generate();
    rate(&fakes, VES, 2, "40");
    open(&fakes, bolivares(user, 100)).await;
    for day in [1, 7, 30] {
        held(&fakes, user, day, (AssetClass::Bank, COP, "10.00"));
    }

    let home = dashboard(&fakes, user).await;
    assert_eq!(
        totals(&home),
        [
            line(COP, "40.00, 30.00 (300.00), -, -"),
            line(VES, "1.00, 0.75 (300.00), -, -"),
        ]
    );
}

#[tokio::test]
async fn a_display_currency_without_a_rate_on_a_baseline_day_loses_its_change_alone() {
    let fakes = at_noon();
    let user = UserId::generate();
    rate(&fakes, USD, 40, "4000");
    rate(&fakes, EUR, 5, "5000");
    open(&fakes, bank(user, 2_000_000)).await;
    for day in [1, 7] {
        held(&fakes, user, day, (AssetClass::Bank, COP, "10000.00"));
    }

    let home = dashboard(&fakes, user).await;
    assert_eq!(
        totals(&home),
        [
            line(COP, "20000.00, 10000.00 (100.00), 10000.00 (100.00), -"),
            line(USD, "5.00, 2.50 (100.00), 2.50 (100.00), -"),
            line(EUR, "4.00, 2.00 (100.00), -, -"),
        ]
    );
}

/// How much the unit price of the investment moved over each period.
fn price_change(home: &Dashboard, investment: &Investment) -> [Option<String>; 3] {
    let id = HoldingId::Investment(investment.id);
    let mut holdings = home.holdings.iter();
    let holding = holdings.find(|holding| holding.id == id).unwrap();
    let change = holding.change.unwrap();
    [change.one_day, change.seven_days, change.thirty_days]
        .map(|percent| percent.map(|percent| percent.decimal().to_string()))
}

#[tokio::test]
async fn a_price_is_compared_with_its_latest_on_or_before_each_day() {
    let fakes = at_noon();
    let user = UserId::generate();
    let old = invest(&fakes, crypto(user)).await;
    record(&fakes, user, old.id, buy("1", "100", noon(40))).await;
    record(&fakes, user, old.id, price_update("110", noon(1))).await;
    record(&fakes, user, old.id, sell("0.5", "121", noon(0))).await;
    let given = invest(&fakes, crypto(user)).await;
    record(&fakes, user, given.id, buy("1", "0", noon(3))).await;
    record(&fakes, user, given.id, price_update("5", noon(0))).await;
    let deposit = invest(&fakes, cdt(user)).await;
    record(
        &fakes,
        user,
        deposit.id,
        money(MovementKind::Deposit, "9", noon(40)),
    )
    .await;
    let unpriced = invest(&fakes, crypto(user)).await;

    let home = dashboard(&fakes, user).await;
    assert_eq!(
        price_change(&home, &old),
        [some("10.00"), some("21.00"), some("21.00")]
    );
    // From a price of 0 there is no percent, and before the first price there is none to compare.
    for investment in [&given, &deposit, &unpriced] {
        assert_eq!(price_change(&home, investment), [None, None, None]);
    }
}

/// The value of the investment, and when its quote is of.
fn valued(home: &Dashboard, investment: &Investment) -> (String, Option<OffsetDateTime>) {
    let id = HoldingId::Investment(investment.id);
    let mut holdings = home.holdings.iter();
    let holding = holdings.find(|holding| holding.id == id).unwrap();
    (holding.value.amount().to_string(), holding.quote_at)
}

/// A person's crypto that follows the instrument: `quantity` of it, bought at `price` so many days
/// ago.
async fn bought(
    fakes: &Fakes,
    user: UserId,
    instrument: InstrumentId,
    (quantity, price, days): (&str, &str, i64),
) -> Investment {
    let held = invest(fakes, coins(user, instrument)).await;
    record(fakes, user, held.id, buy(quantity, price, noon(days))).await;
    held
}

#[tokio::test]
async fn a_linked_investment_is_worth_its_market_price_in_every_figure() {
    let fakes = at_noon();
    let user = UserId::generate();
    rate(&fakes, USD, 0, "4000");
    let coin = fakes.list_coin();
    fakes.prices.quote(coin, "88250.55", noon(6));
    // Each rounds a half of a cent up on its own, and the sum is of what is shown.
    let one = bought(&fakes, user, coin, ("0.1", "50000", 3)).await;
    let other = bought(&fakes, user, coin, ("0.3", "50000", 3)).await;
    let unlinked = invest(&fakes, crypto(user)).await;
    record(&fakes, user, unlinked.id, buy("1", "0.01", noon(3))).await;
    let account = open(&fakes, cash(user, 100)).await;

    let home = dashboard(&fakes, user).await;

    let at = Some(noon(6));
    assert_eq!(valued(&home, &one), ("8825.06".to_owned(), at));
    assert_eq!(valued(&home, &other), ("26475.17".to_owned(), at));
    assert_eq!(valued(&home, &unlinked), ("0.01".to_owned(), None));
    let mut holdings = home.holdings.iter();
    let account = holdings.find(|holding| holding.id == HoldingId::Account(account.id));
    assert_eq!(account.unwrap().quote_at, None);
    // 8825.06 + 26475.17 + 0.01, and a dollar in cash; then the same at 4,000 pesos.
    assert_eq!(
        totals(&home),
        [
            line(COP, "141204960.00, -, -, -"),
            line(USD, "35301.24, -, -, -"),
        ]
    );
    let crypto = &classes(&home, USD)[0];
    assert_eq!(crypto.1, "35300.24, -, -, -");
    let shown: Decimal = parts(&home, USD)
        .into_iter()
        .map(|(_, part)| part.unwrap().parse::<Decimal>().unwrap())
        .sum();
    assert_eq!(shown.to_string(), "35301.24");
}

#[tokio::test]
async fn a_market_price_is_compared_with_each_days_close_or_else_with_the_price_entered_by_then() {
    let fakes = at_noon();
    let user = UserId::generate();
    let coin = fakes.list_coin();
    fakes.prices.quote(coin, "120", noon(0));
    fakes.prices.close(coin, days_ago(1), "100");
    fakes.prices.close(coin, days_ago(30), "240");
    // A day no period asks for.
    fakes.prices.close(coin, days_ago(2), "1");
    let old = bought(&fakes, user, coin, ("1", "60", 20)).await;
    let new = bought(&fakes, user, coin, ("1", "60", 0)).await;

    let home = dashboard(&fakes, user).await;

    // 7 days ago the instrument has no close: the price entered 20 days ago stands in, and for the
    // investment bought today there is none.
    assert_eq!(
        price_change(&home, &old),
        [some("20.00"), some("100.00"), some("-50.00")]
    );
    assert_eq!(
        price_change(&home, &new),
        [some("20.00"), None, some("-50.00")]
    );
    let [_, one_day, seven_days, thirty_days] = [0, 1, 7, 30].map(days_ago);
    let asked = (vec![coin], vec![one_day, seven_days, thirty_days]);
    assert_eq!(fakes.prices.asked(), [asked]);
}

#[tokio::test]
async fn without_a_market_value_the_value_and_the_change_are_those_entered() {
    let fakes = at_noon();
    let user = UserId::generate();
    let [unquoted, beyond] = [(); 2].map(|()| fakes.list_coin());
    // At this price the holding is worth 10^18, which no value holds.
    fakes.prices.quote(beyond, "500000000000000000", noon(0));
    fakes.prices.close(beyond, days_ago(1), "1");
    for coin in [unquoted, beyond] {
        let held = bought(&fakes, user, coin, ("2", "100", 40)).await;
        record(&fakes, user, held.id, price_update("110", noon(0))).await;

        let home = dashboard(&fakes, user).await;

        assert_eq!(valued(&home, &held), ("220.00".to_owned(), None));
        assert_eq!(
            price_change(&home, &held),
            [some("10.00"), some("10.00"), some("10.00")]
        );
    }
}

#[tokio::test]
async fn the_prices_are_read_only_for_what_is_held_and_their_failure_is_unavailable() {
    let fakes = at_noon();
    let user = UserId::generate();
    fakes.prices.outage.set(true);
    let unlinked = invest(&fakes, crypto(user)).await;
    record(&fakes, user, unlinked.id, buy("1", "5", noon(0))).await;
    let archived = invest(&fakes, coins(user, fakes.list_coin())).await;
    let archive = ArchiveInvestmentInput {
        user,
        id: archived.id,
    };
    fakes.archive_investment().execute(archive).await.unwrap();
    dashboard(&fakes, user).await;
    assert_eq!(fakes.prices.asked(), []);

    invest(&fakes, coins(user, fakes.list_coin())).await;
    assert_unavailable(fakes.get_dashboard().execute(user).await);
}

#[tokio::test]
async fn the_activity_is_the_ten_latest_movements_but_price_updates() {
    let fakes = at_noon();
    let user = UserId::generate();
    let kept = invest(&fakes, stocks(user)).await;
    for day in 3..13 {
        record(&fakes, user, kept.id, buy("2", "1.5", noon(day))).await;
    }
    record(&fakes, user, kept.id, price_update("3", noon(0))).await;
    // Sold whole at a price that no value holds, and archived: it shows all the same.
    let sold = invest(&fakes, crypto(user)).await;
    let all = "999999999999999999";
    record(&fakes, user, sold.id, buy(all, "1", noon(2))).await;
    record(&fakes, user, sold.id, sell(all, "2", noon(1))).await;
    let archive = ArchiveInvestmentInput { user, id: sold.id };
    fakes.archive_investment().execute(archive).await.unwrap();

    let home = dashboard(&fakes, user).await;
    let activity = home.activity.iter().map(|activity| {
        let Activity::Movement(activity) = activity else {
            panic!("no transaction was recorded: {activity:?}");
        };
        let amount = activity.amount().map(|amount| amount.amount().to_string());
        (activity.movement.occurred_at(), activity.investment, amount)
    });
    let mut expected = vec![
        (noon(1), sold.id, None),
        (noon(2), sold.id, some("999999999999999999.00")),
    ];
    expected.extend((3..11).map(|day| (noon(day), kept.id, some("3.00"))));
    assert_eq!(activity.collect::<Vec<_>>(), expected);
    assert!(
        home.holdings
            .iter()
            .all(|holding| holding.name == kept.name)
    );
}

/// An empty bank account called `text`.
fn named(user: UserId, text: &str) -> CreateAccountInput {
    CreateAccountInput {
        name: name(text),
        ..bank(user, 0)
    }
}

#[tokio::test]
async fn the_activity_holds_the_transactions_of_every_account_among_the_movements() {
    let fakes = at_noon();
    let user = UserId::generate();
    let another = UserId::generate();
    let others = open(&fakes, bank(another, 500)).await;
    spend(&fakes, another, expense(others.id, 100, noon(0))).await;
    let kept = open(&fakes, bank(user, 500)).await;
    let closed = open(&fakes, named(user, "Vieja")).await;
    let earned = spend(&fakes, user, income(closed.id, 700, noon(4))).await;
    let spent = spend(&fakes, user, expense(closed.id, 700, noon(2))).await;
    let latest = spend(&fakes, user, expense(kept.id, 250, noon(1))).await;
    let archive = ArchiveAccountInput {
        user,
        id: closed.id,
    };
    fakes.archive_account().execute(archive).await.unwrap();
    let coin = invest(&fakes, crypto(user)).await;
    record(&fakes, user, coin.id, buy("1", "5", noon(3))).await;

    let home = dashboard(&fakes, user).await;

    let [last, second, bought, first] = home.activity.try_into().unwrap();
    assert!(matches!(bought, Activity::Movement(bought) if bought.investment == coin.id));
    for (shown, recorded, account) in [
        (last, latest, &kept),
        (second, spent, &closed),
        (first, earned, &closed),
    ] {
        let details = recorded.transaction.details;
        let expected = TransactionActivity {
            id: recorded.transaction.id,
            account: account.id,
            account_name: account.name.clone(),
            category: details.category,
            amount: details.amount,
            currency: account.currency,
            occurred_at: details.occurred_at,
        };
        assert_eq!(shown, Activity::Transaction(expected));
    }
}

#[tokio::test]
async fn the_activity_holds_a_transfer_with_what_both_accounts_are_called_today() {
    let fakes = at_noon();
    let user = UserId::generate();
    let pesos = open(&fakes, bank(user, 500)).await;
    let spent = spend(&fakes, user, expense(pesos.id, 100, noon(2))).await;
    let closed = open(&fakes, named(user, "Vieja")).await;
    let made = transferred(&fakes, user, transfer(pesos.id, closed.id, 250, noon(1))).await;
    let back = transferred(&fakes, user, transfer(closed.id, pesos.id, 250, noon(3))).await;
    let archive = ArchiveAccountInput {
        user,
        id: closed.id,
    };
    fakes.archive_account().execute(archive).await.unwrap();
    let another = UserId::generate();

    let home = dashboard(&fakes, user).await;

    let shown = |done: &Transferred, from: &Account, to: &Account| {
        Activity::Transfer(TransferActivity {
            id: done.transfer.id,
            money: done.transfer.money,
            from_name: from.name.clone(),
            to_name: to.name.clone(),
            sent_currency: from.currency,
            received_currency: to.currency,
            occurred_at: done.transfer.occurred_at,
        })
    };
    let [latest, between, first] = home.activity.try_into().unwrap();
    assert_eq!(latest, shown(&made, &pesos, &closed));
    assert!(matches!(between, Activity::Transaction(done) if done.id == spent.transaction.id));
    assert_eq!(first, shown(&back, &closed, &pesos));
    assert_eq!(dashboard(&fakes, another).await.activity, []);
}

#[tokio::test]
async fn each_source_of_the_rates_is_credited_once() {
    let fakes = at_noon();
    let user = UserId::generate();
    assert_eq!(dashboard(&fakes, user).await.sources, []);
    rate(&fakes, USD, 40, "4000");
    rate(&fakes, USD, 3, "4100");
    assert_eq!(dashboard(&fakes, user).await.sources, [TRM]);
    rate(&fakes, EUR, 40, "5000");
    rate(&fakes, VES, 40, "40");
    assert_eq!(dashboard(&fakes, user).await.sources, [TRM, PAIRS]);
}

#[tokio::test]
async fn the_market_is_credited_once_after_the_rates_and_only_when_it_values_a_holding() {
    let fakes = at_noon();
    let user = UserId::generate();
    rate(&fakes, USD, 40, "4000");
    rate(&fakes, EUR, 40, "5000");
    let [beyond, coin, other] = [(); 3].map(|()| fakes.list_coin());
    // At this price the holding is worth 10^18, which no value holds.
    fakes.prices.quote(beyond, "500000000000000000", noon(0));
    fakes.prices.quote(coin, "120", noon(0));
    fakes.prices.quote(other, "7", noon(0));
    bought(&fakes, user, beyond, ("2", "100", 3)).await;
    assert_eq!(dashboard(&fakes, user).await.sources, [TRM, PAIRS]);

    for instrument in [coin, other] {
        bought(&fakes, user, instrument, ("1", "60", 3)).await;
    }

    let sources = dashboard(&fakes, user).await.sources;
    assert_eq!(sources, [TRM, PAIRS, FAKE_MARKET_SOURCE]);
}

#[tokio::test]
async fn it_is_unavailable_while_either_read_fails() {
    let user = UserId::generate();
    for (store, rates) in [(true, false), (false, true)] {
        let fakes = at_noon();
        fakes.dashboard.outage.set(store);
        fakes.rates.outage.set(rates);
        assert_unavailable(fakes.get_dashboard().execute(user).await);
    }
}

/// Rates that fail with an error no other fake gives.
struct NoRates;

#[async_trait]
impl ExchangeRates for NoRates {
    async fn in_force(&self, _days: &[Date]) -> Result<Vec<ExchangeRate>, CapitalError> {
        Err(CapitalError::Unavailable(Box::new(FigureTooLarge)))
    }
}

#[tokio::test]
async fn when_both_reads_fail_the_error_is_the_stores() {
    let fakes = at_noon();
    fakes.dashboard.outage.set(true);
    let without_rates = GetDashboard {
        rates: Arc::new(NoRates),
        ..fakes.get_dashboard()
    };
    let error = without_rates.execute(UserId::generate()).await.unwrap_err();
    assert_eq!(error.source().unwrap().to_string(), "the fake is down");
}

#[tokio::test]
async fn it_is_unavailable_when_a_total_passes_every_figure() {
    let fakes = at_noon();
    let user = UserId::generate();
    rate(&fakes, USD, 0, "99999999999999");
    let fortune = CreateAccountInput {
        balance: balance(i64::MAX),
        ..cash(user, 0)
    };
    open(&fakes, fortune).await;

    let error = fakes.get_dashboard().execute(user).await.unwrap_err();
    assert_eq!(error.code(), CapitalError::UNAVAILABLE);
    assert_eq!(
        error.source().unwrap().to_string(),
        FigureTooLarge.to_string()
    );
}
