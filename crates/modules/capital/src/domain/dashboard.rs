//! `Dashboard`: everything Home shows a person of their capital, put together from what is stored
//! the market prices and the rates in force (BAR-22 spec §3.8 to §3.11; ADR-0049).

use std::fmt;

use barras_kernel::{Currency, Money};
use rust_decimal::Decimal;
use time::Date;

use crate::domain::account::Account;
use crate::domain::activity::{
    self, Activity, MovementActivity, TransactionActivity, TransferActivity,
};
use crate::domain::amount::AmountError;
use crate::domain::asset_class::AssetClass;
use crate::domain::capital_figure::{self, CapitalFigure, ClassSum, DayCapital, UnconvertedSum};
use crate::domain::conversion::DayRates;
use crate::domain::dashboard_holding::{
    self, ClassCount, Holding, HoldingFigure, PricedInvestment,
};
use crate::domain::exchange_rate::{Attribution, ExchangeRate};
use crate::domain::figure::{Figure, FigureTooLarge};
use crate::domain::periods::Periods;
use crate::domain::valuation::{self, InstrumentPrice};

/// What a snapshot keeps of one class in one currency: an amount at two places by the rule of
/// `Money`, below 0 when the accounts of the class owed more than the class held (ADR-0055).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct DayAmount(Decimal);

/// A person's money is personal data, as an account's `Balance` is: no log shows it.
impl fmt::Debug for DayAmount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DayAmount(******)")
    }
}

impl DayAmount {
    /// Keeps the amount at two places. One with more places or more than 18 integer digits is
    /// refused, never rounded.
    pub fn new(amount: Decimal) -> Result<Self, AmountError> {
        let amount = Money::checked_amount(amount).map_err(|_| AmountError::NotAnAmount)?;
        Ok(Self(amount))
    }
}

impl From<DayAmount> for Figure {
    fn from(amount: DayAmount) -> Self {
        Self::of_amount(amount.0)
    }
}

/// What a person held of one class in one currency on a past day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DaySum {
    pub day: Date,
    pub class: AssetClass,
    pub currency: Currency,
    pub amount: DayAmount,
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
    /// The newest movements but price updates, those of archived investments included: as many as
    /// the latest activity shows, or all there are.
    pub movements: Vec<MovementActivity>,
    /// The newest transactions, those of archived accounts included: as many too.
    pub transactions: Vec<TransactionActivity>,
    /// The newest transfers, those of archived accounts included: as many too.
    pub transfers: Vec<TransferActivity>,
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
    /// The latest activity, newest first.
    pub activity: Vec<Activity>,
    /// Whom the rates are owed to, then whom the market prices that value a holding are, each once.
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
        let held = stored.investments.iter().map(|priced| &priced.investment);
        let owed = rates.iter().flat_map(|rate| &rate.attributions);
        let sources = Attribution::each_once(owed.chain(valuation::owed_to(held, prices)));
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
            activity: activity::latest(stored.movements, stored.transactions, stored.transfers),
            sources,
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

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;
    use time::macros::date;

    use super::*;
    use crate::application::tests::{balance, name};
    use crate::domain::account::{AccountId, NewAccount};
    use crate::domain::account_kind::AccountKind;
    use crate::domain::exchange_rate::tests::pesos;
    use crate::domain::figure::tests::figure;

    const DAY: Date = date!(2026 - 12 - 17);

    #[test]
    fn a_day_s_amount_is_signed_within_the_bounds_of_money_and_hidden() {
        let amount = |text: &str| DayAmount::new(text.parse().unwrap());
        for text in ["-999999999999999999.99", "-0.01", "0.00", "5.00"] {
            assert_eq!(Figure::from(amount(text).unwrap()), figure(text));
        }
        for text in ["-1000000000000000000", "1000000000000000000", "0.001"] {
            assert_eq!(amount(text), Err(AmountError::NotAnAmount), "{text}");
        }
        assert_eq!(format!("{:?}", amount("5").unwrap()), "DayAmount(******)");
    }

    #[test]
    fn each_figure_is_of_the_rates_and_the_snapshots_of_its_day() {
        let baselines = Periods::before(DAY);
        let sum = |day, cents| DaySum {
            day,
            class: AssetClass::Bank,
            currency: Currency::COP,
            amount: DayAmount::new(Decimal::new(cents, 2)).unwrap(),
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
        let rates = [ExchangeRate {
            day: baselines.one_day,
            currency: Currency::USD,
            pesos: pesos("4000"),
            attributions: vec![],
        }];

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
