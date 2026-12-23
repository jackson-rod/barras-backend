//! `Dashboard`: everything Home shows a person of their capital, put together from what is stored
//! the market prices and the rates in force (BAR-22 spec §3.8 to §3.11; ADR-0049).

use barras_kernel::Currency;
use time::Date;

use crate::domain::account::Account;
use crate::domain::activity::Activity;
use crate::domain::amount::Value;
use crate::domain::asset_class::AssetClass;
use crate::domain::capital_figure::{self, CapitalFigure, ClassSum, DayCapital, UnconvertedSum};
use crate::domain::conversion::DayRates;
use crate::domain::dashboard_holding::{
    self, ClassCount, Holding, HoldingFigure, PricedInvestment,
};
use crate::domain::exchange_rate::{Attribution, ExchangeRate};
use crate::domain::figure::FigureTooLarge;
use crate::domain::periods::Periods;
use crate::domain::valuation::InstrumentPrice;

/// What a person held of one class in one currency on a past day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DaySum {
    pub day: Date,
    pub class: AssetClass,
    pub currency: Currency,
    pub amount: Value,
}

/// What is stored of one person, all of one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoredCapital {
    /// The active accounts.
    pub accounts: Vec<Account>,
    /// The active investments.
    pub investments: Vec<PricedInvestment>,
    /// The snapshots of the baseline days, in any order.
    pub snapshots: Vec<DaySum>,
    /// The latest activity, newest first.
    pub activity: Vec<Activity>,
}

/// The capital shown in one currency, with each holding's part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrencyBlock {
    pub capital: CapitalFigure,
    pub holdings: Vec<HoldingFigure>,
}

/// What Home shows of a person's capital.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dashboard {
    /// The day in Bogotá whose figures these are.
    pub day: Date,
    /// What is held in a currency without a rate today, which no figure counts.
    pub unconverted: Vec<UnconvertedSum>,
    /// One per offered currency that has a rate today, the peso's always among them.
    pub blocks: Vec<CurrencyBlock>,
    pub classes: Vec<ClassCount>,
    pub holdings: Vec<Holding>,
    pub activity: Vec<Activity>,
    /// Who to credit for the rates, each once.
    pub sources: Vec<Attribution>,
}

impl Dashboard {
    /// Puts together the dashboard of `day`, whose figures are compared with those of
    /// `baselines`. `prices` are those in force of the instruments its investments follow, with
    /// their closes of the baselines, and `rates` those in force on each of the four days.
    pub fn of(
        day: Date,
        baselines: Periods<Date>,
        stored: StoredCapital,
        prices: &[InstrumentPrice],
        rates: &[ExchangeRate],
    ) -> Result<Self, FigureTooLarge> {
        let todays = DayRates::of(day, rates);
        let accounts = stored.accounts.into_iter().map(Holding::from);
        let investments = stored.investments.into_iter();
        let investments =
            investments.map(|priced| Holding::of_investment(priced, baselines, prices));
        let holdings = dashboard_holding::in_order(accounts.chain(investments).collect(), &todays)?;
        let held = capital_figure::by_class_and_currency(holdings.iter().map(Holding::sum))?;
        let today = DayCapital::today(&held, todays.clone());
        let then = baselines
            .map(|day| today.baseline(&held_on(day, &stored.snapshots), DayRates::of(day, rates)));
        let block = |capital: CapitalFigure| {
            Ok(CurrencyBlock {
                holdings: dashboard_holding::shown_in(capital.currency, &holdings, &todays)?,
                capital,
            })
        };
        Ok(Self {
            day,
            unconverted: capital_figure::unconverted(&held, &todays)?,
            blocks: capital_figure::figures(&today, &then)?
                .into_iter()
                .map(block)
                .collect::<Result<_, _>>()?,
            classes: dashboard_holding::count_by_class(&holdings),
            holdings,
            activity: stored.activity,
            sources: sources_of(rates),
        })
    }
}

fn held_on(day: Date, snapshots: &[DaySum]) -> Vec<ClassSum> {
    let of_the_day = snapshots.iter().filter(|sum| sum.day == day);
    of_the_day
        .map(|sum| ClassSum {
            class: sum.class,
            currency: sum.currency,
            amount: sum.amount.into(),
        })
        .collect()
}

/// Every attribution behind the rates, each once, in the order they first come.
fn sources_of(rates: &[ExchangeRate]) -> Vec<Attribution> {
    let mut sources = Vec::new();
    for attribution in rates.iter().flat_map(|rate| &rate.attributions) {
        if !sources.contains(attribution) {
            sources.push(*attribution);
        }
    }
    sources
}

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;
    use time::OffsetDateTime;
    use time::macros::date;

    use super::*;
    use crate::application::tests::{balance, name};
    use crate::domain::account::{AccountId, NewAccount};
    use crate::domain::account_kind::AccountKind;
    use crate::domain::exchange_rate::tests::pesos;
    use crate::domain::figure::tests::figure;

    const DAY: Date = date!(2026 - 12 - 17);

    const FIRST: Attribution = Attribution {
        source: "first",
        text: "The first",
        link: "https://first.example",
    };

    const SECOND: Attribution = Attribution {
        source: "second",
        ..FIRST
    };

    fn rate(day: Date, currency: Currency, attributions: &[Attribution]) -> ExchangeRate {
        ExchangeRate {
            day,
            currency,
            pesos: pesos("4000"),
            attributions: attributions.to_vec(),
        }
    }

    #[test]
    fn a_source_is_credited_once_where_it_first_comes() {
        let rates = [
            rate(DAY, Currency::USD, &[FIRST]),
            rate(DAY, Currency::EUR, &[FIRST, SECOND]),
            rate(DAY, Currency::VES, &[SECOND, FIRST]),
        ];
        assert_eq!(sources_of(&rates), [FIRST, SECOND]);
        assert_eq!(sources_of(&[]), []);
    }

    #[test]
    fn each_figure_is_of_the_rates_and_the_snapshots_of_its_day() {
        let baselines = Periods::before(DAY);
        let sum = |day, cents| DaySum {
            day,
            class: AssetClass::Bank,
            currency: Currency::COP,
            amount: Value::new(Decimal::new(cents, 2)).unwrap(),
        };
        let account = NewAccount {
            id: AccountId::generate(),
            name: name("Ahorros"),
            kind: AccountKind::Cash,
            institution: None,
            currency: Currency::COP,
            balance: balance(1_000),
        };
        let stored = StoredCapital {
            accounts: vec![account.open(OffsetDateTime::UNIX_EPOCH)],
            snapshots: vec![sum(baselines.thirty_days, 100), sum(baselines.one_day, 700)],
            ..StoredCapital::default()
        };
        // A rate of a past day alone puts no currency on the screen.
        let rates = [rate(baselines.one_day, Currency::USD, &[])];

        let home = Dashboard::of(DAY, baselines, stored, &[], &rates).unwrap();
        assert_eq!(home.blocks.len(), 1);
        let change = home.blocks[0].capital.total.change;
        let amounts = change.map(|change| change.map(|change| change.amount));
        assert_eq!(
            (amounts.one_day, amounts.seven_days, amounts.thirty_days),
            (Some(figure("3.00")), None, Some(figure("9.00")))
        );
    }
}
