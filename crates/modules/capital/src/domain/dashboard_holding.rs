//! `Holding`: an account or an investment as Home lists it (BAR-22 spec §3.10, §3.11; BAR-26 plan
//! R4, S12), an investment at its market price when it has one in force (ADR-0049).

use std::cmp::Reverse;
use std::fmt;

use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{Currency, Institution};
use time::{Date, OffsetDateTime};

use crate::domain::account::{Account, AccountId};
use crate::domain::asset_class::AssetClass;
use crate::domain::capital_figure::ClassSum;
use crate::domain::change::{self, Percent};
use crate::domain::conversion::DayRates;
use crate::domain::figure::{Figure, FigureTooLarge};
use crate::domain::investment::{Investment, InvestmentId};
use crate::domain::name::Name;
use crate::domain::periods::Periods;
use crate::domain::quantity::{HeldQuantity, UnitPrice};
use crate::domain::valuation::{AtMarket, InstrumentPrice};

/// Which account or which investment a holding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoldingId {
    Account(AccountId),
    Investment(InvestmentId),
}

impl HoldingId {
    /// What orders two holdings whatever they are.
    fn rank(self) -> impl Ord {
        match self {
            Self::Account(id) => id.as_uuid(),
            Self::Investment(id) => id.as_uuid(),
        }
    }
}

impl fmt::Display for HoldingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Account(id) => id.fmt(f),
            Self::Investment(id) => id.fmt(f),
        }
    }
}

/// An investment with the unit price it had at the end of each baseline day: that of its latest
/// movement with one, dated on or before the day. `None` without such a movement, as always for a
/// bank product, whose movements are of money.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PricedInvestment {
    pub investment: Investment,
    pub past_prices: Periods<Option<UnitPrice>>,
}

/// An account or an investment, in its own currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holding {
    pub id: HoldingId,
    pub name: Name,
    /// An account counts as `bank`, cash included.
    pub class: AssetClass,
    /// `None` for cash alone.
    pub institution: Option<Institution>,
    pub currency: Currency,
    pub value: Figure,
    /// When the quote that gives its value is of. `None` when its value is what the person
    /// entered: always for an account, whose balance comes from what they record.
    pub quote_at: Option<OffsetDateTime>,
    /// `None` for an account: its money is its value.
    pub quantity: Option<HeldQuantity>,
    /// How much its unit price moved over each period; `None` for an account, which has no price.
    pub change: Option<Periods<Option<Percent>>>,
}

impl From<Account> for Holding {
    fn from(account: Account) -> Self {
        Self {
            id: HoldingId::Account(account.id),
            name: account.name,
            class: AssetClass::Bank,
            institution: account.institution,
            currency: account.currency,
            value: account.balance.into(),
            quote_at: None,
            quantity: None,
            change: None,
        }
    }
}

impl Holding {
    /// The investment at its market price when one of `prices` values it, and at its stored value
    /// otherwise. Its change is of the price that values it: the market's is compared with the
    /// instrument's close of each of `baselines`, or with the unit price the investment had there
    /// when the instrument has no close that day.
    pub fn of_investment(
        priced: PricedInvestment,
        baselines: Periods<Date>,
        prices: &[InstrumentPrice],
    ) -> Self {
        let PricedInvestment {
            investment,
            past_prices,
        } = priced;
        let market = AtMarket::of(&investment, prices);
        let now = market.map_or(investment.last_price, |market| Some(market.unit_price));
        let since = |(entered, day): (Option<UnitPrice>, Date)| {
            let close = market.and_then(|market| market.close_of(day));
            change::of_price(close.or(entered)?, now?)
        };
        Self {
            id: HoldingId::Investment(investment.id),
            change: Some(past_prices.zip(baselines).map(since)),
            name: investment.name,
            class: investment.class,
            institution: Some(investment.institution),
            currency: investment.currency,
            value: market
                .map_or(investment.value, |market| market.value)
                .into(),
            quote_at: market.map(|market| market.quoted.quote_at),
            quantity: Some(investment.quantity),
        }
    }

    /// What it adds to its class.
    pub fn sum(&self) -> ClassSum {
        ClassSum {
            class: self.class,
            currency: self.currency,
            amount: self.value,
        }
    }
}

/// A holding's value in the currency of a figure; `None` when its own has no rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldingFigure {
    pub id: HoldingId,
    pub value: Option<Figure>,
}

/// Each holding's value in `currency`, in their order.
pub fn shown_in(
    currency: Currency,
    holdings: &[Holding],
    rates: &DayRates,
) -> Result<Vec<HoldingFigure>, FigureTooLarge> {
    let shown = |holding: &Holding| {
        let value = rates.convert(holding.value, holding.currency, currency)?;
        Ok(HoldingFigure {
            id: holding.id,
            value,
        })
    };
    holdings.iter().map(shown).collect()
}

/// The holdings by class, then by value in pesos, the largest first and those without a rate last,
/// then by id.
pub fn in_order(holdings: Vec<Holding>, rates: &DayRates) -> Result<Vec<Holding>, FigureTooLarge> {
    let in_pesos = shown_in(Currency::COP, &holdings, rates)?;
    let mut valued: Vec<_> = in_pesos.into_iter().zip(holdings).collect();
    valued.sort_by_key(|(pesos, holding)| {
        let class = AssetClass::ALL
            .iter()
            .position(|class| *class == holding.class);
        (class, Reverse(pesos.value), holding.id.rank())
    });
    Ok(valued.into_iter().map(|(_, holding)| holding).collect())
}

/// How many investments and how many accounts a person has in one class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassCount {
    pub class: AssetClass,
    pub investments: usize,
    pub accounts: usize,
}

/// The count of every class, in the order of `AssetClass::ALL`.
pub fn count_by_class(holdings: &[Holding]) -> Vec<ClassCount> {
    let count = |&class| {
        let of_class = holdings.iter().filter(|holding| holding.class == class);
        let (accounts, investments): (Vec<_>, Vec<_>) =
            of_class.partition(|holding| matches!(holding.id, HoldingId::Account(_)));
        ClassCount {
            class,
            investments: investments.len(),
            accounts: accounts.len(),
        }
    };
    AssetClass::ALL.iter().map(count).collect()
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::application::tests::name;
    use crate::domain::exchange_rate::ExchangeRate;
    use crate::domain::exchange_rate::tests::pesos;
    use crate::domain::figure::tests::figure;

    fn account(class: AssetClass, currency: Currency, value: &str) -> Holding {
        Holding {
            id: HoldingId::Account(AccountId::generate()),
            name: name("Ahorros"),
            class,
            institution: None,
            currency,
            value: figure(value),
            quote_at: None,
            quantity: None,
            change: None,
        }
    }

    fn investment(class: AssetClass, currency: Currency, value: &str) -> Holding {
        Holding {
            id: HoldingId::Investment(InvestmentId::generate()),
            ..account(class, currency, value)
        }
    }

    /// Dollars at 4,000 pesos, and no other rate.
    fn rates() -> DayRates {
        let day = date!(2026 - 12 - 17);
        let rate = ExchangeRate {
            day,
            currency: Currency::USD,
            pesos: pesos("4000"),
            attributions: Vec::new(),
        };
        DayRates::of(day, &[rate])
    }

    #[test]
    fn holdings_go_by_class_then_by_value_in_pesos_then_by_id() {
        // Made in this order, so each id is past the one before it.
        let first = investment(AssetClass::Bank, Currency::COP, "8000.00");
        let expected = vec![
            investment(AssetClass::Crypto, Currency::COP, "1.00"),
            investment(AssetClass::Stocks, Currency::COP, "2.00"),
            investment(AssetClass::Bank, Currency::USD, "3.00"),
            first,
            account(AssetClass::Bank, Currency::USD, "2.00"),
            account(AssetClass::Bank, Currency::COP, "0.00"),
            account(AssetClass::Bank, Currency::VES, "9.00"),
            investment(AssetClass::Bank, Currency::VES, "99999.00"),
        ];
        let shuffled = [5, 7, 4, 1, 6, 3, 0, 2].map(|place: usize| expected[place].clone());
        assert_eq!(in_order(shuffled.to_vec(), &rates()), Ok(expected));
    }

    #[test]
    fn each_holding_is_shown_in_a_currency_that_its_own_reaches() {
        let holdings = [
            account(AssetClass::Bank, Currency::COP, "6000.00"),
            investment(AssetClass::Bank, Currency::VES, "1.00"),
        ];
        let expected = vec![
            HoldingFigure {
                id: holdings[0].id,
                value: Some(figure("1.50")),
            },
            HoldingFigure {
                id: holdings[1].id,
                value: None,
            },
        ];
        assert_eq!(shown_in(Currency::USD, &holdings, &rates()), Ok(expected));
    }

    #[test]
    fn every_class_is_counted_the_empty_ones_too() {
        let holdings = [
            account(AssetClass::Bank, Currency::COP, "1.00"),
            investment(AssetClass::Bank, Currency::COP, "1.00"),
            account(AssetClass::Bank, Currency::COP, "1.00"),
            investment(AssetClass::Crypto, Currency::USD, "1.00"),
        ];
        let expected = [
            (AssetClass::Crypto, 1, 0),
            (AssetClass::Stocks, 0, 0),
            (AssetClass::Bank, 1, 2),
        ]
        .map(|(class, investments, accounts)| ClassCount {
            class,
            investments,
            accounts,
        });
        assert_eq!(count_by_class(&holdings), expected);
    }

    #[test]
    fn a_holding_is_written_as_its_own_id() {
        let (account, investment) = (AccountId::generate(), InvestmentId::generate());
        assert_eq!(
            [
                HoldingId::Account(account).to_string(),
                HoldingId::Investment(investment).to_string()
            ],
            [account.to_string(), investment.to_string()]
        );
    }
}
