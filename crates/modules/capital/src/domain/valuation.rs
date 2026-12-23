//! `Valuation`: whether an investment is worth its market price or what its movements entered
//! (ADR-0049; BAR-36 plan R6). One function decides it, for Home and for the list of investments.
//! Nothing is written: the stored value stays, and is what an investment falls back to.

use barras_kernel::InstrumentId;
use rust_decimal::Decimal;
use time::{Date, OffsetDateTime};

use crate::domain::amount::Value;
use crate::domain::exchange_rate::Attribution;
use crate::domain::holding;
use crate::domain::investment::Investment;
use crate::domain::quantity::UnitPrice;

/// What an instrument closed a day of Bogotá at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayClose {
    pub day: Date,
    pub price: Decimal,
}

/// An instrument's market price in force, in its own currency, which is that of every investment
/// that follows it. Its numbers are markets', not yet held to the bounds of a unit price: one past
/// them values nothing, and fails nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentPrice {
    pub instrument: InstrumentId,
    pub price: Decimal,
    /// When the quote is of.
    pub quote_at: OffsetDateTime,
    /// One for each baseline day asked for on which the instrument traded, in any order.
    pub closes: Vec<DayClose>,
    /// Whom the price and the closes are owed to.
    pub attributions: Vec<Attribution>,
}

/// What an instrument closed at, on the day being recorded, in its own currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstrumentClose {
    pub instrument: InstrumentId,
    pub price: UnitPrice,
}

/// What values an investment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Valuation {
    /// Its movements: it is worth its stored value.
    Entered,
    /// The quote in force of the instrument it follows: its quantity at the quote's price.
    Market {
        value: Value,
        quote_at: OffsetDateTime,
    },
}

impl Valuation {
    /// What values the investment, given the prices in force of the instruments followed.
    pub fn of(investment: &Investment, prices: &[InstrumentPrice]) -> Self {
        AtMarket::of(investment, prices).map_or(Self::Entered, |market| Self::Market {
            value: market.value,
            quote_at: market.quoted.quote_at,
        })
    }
}

/// Whom the prices that value `investments` are owed to, once per investment valued by one: a price
/// in force that values nothing is owed to nobody.
pub(crate) fn owed_to<'a>(
    investments: impl Iterator<Item = &'a Investment>,
    prices: &'a [InstrumentPrice],
) -> impl Iterator<Item = &'a Attribution> {
    investments
        .filter_map(|investment| AtMarket::of(investment, prices))
        .flat_map(|market| &market.quoted.attributions)
}

/// An investment, and what values it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValuedInvestment {
    pub investment: Investment,
    pub valuation: Valuation,
}

/// An investment worth its market price: its value, and the unit price that gives it.
#[derive(Debug, Clone, Copy)]
pub(super) struct AtMarket<'a> {
    pub(super) value: Value,
    pub(super) unit_price: UnitPrice,
    pub(super) quoted: &'a InstrumentPrice,
}

impl<'a> AtMarket<'a> {
    /// `None` when the investment follows no instrument, when its instrument has no price in force,
    /// and when the price or the product is past what capital's figures hold.
    pub(super) fn of(investment: &Investment, prices: &'a [InstrumentPrice]) -> Option<Self> {
        let instrument = investment.instrument?;
        let quoted = prices.iter().find(|price| price.instrument == instrument)?;
        let unit_price = UnitPrice::new(quoted.price).ok()?;
        Some(Self {
            value: holding::value(investment.quantity, unit_price).ok()?,
            unit_price,
            quoted,
        })
    }

    /// What the instrument closed the day at; `None` when it did not trade that day.
    pub(super) fn close_of(&self, day: Date) -> Option<UnitPrice> {
        let close = self.quoted.closes.iter().find(|close| close.day == day)?;
        UnitPrice::new(close.price).ok()
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{Currency, Institution};

    use super::*;
    use crate::application::tests::name;
    use crate::domain::asset_class::AssetClass;
    use crate::domain::investment::{InvestmentId, NewInvestment};
    use crate::domain::quantity::HeldQuantity;
    use crate::testing::FAKE_MARKET_SOURCE;

    const AT: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn decimal(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    /// Crypto that follows the instrument and holds the quantity.
    fn holding_of(quantity: &str, instrument: Option<InstrumentId>) -> Investment {
        let new = NewInvestment {
            id: InvestmentId::generate(),
            name: name("BTC"),
            class: AssetClass::Crypto,
            institution: Institution::Binance,
            currency: Currency::USD,
            instrument,
        };
        Investment {
            quantity: HeldQuantity::new(decimal(quantity)).unwrap(),
            ..new.open(AT)
        }
    }

    fn quoted(instrument: InstrumentId, price: Decimal) -> InstrumentPrice {
        InstrumentPrice {
            instrument,
            price,
            quote_at: AT,
            closes: Vec::new(),
            attributions: vec![FAKE_MARKET_SOURCE],
        }
    }

    /// What the quantity is worth at the price; `None` when it falls back.
    fn value(quantity: &str, price: Decimal) -> Option<String> {
        let instrument = InstrumentId::generate();
        let investment = holding_of(quantity, Some(instrument));
        match Valuation::of(&investment, &[quoted(instrument, price)]) {
            Valuation::Entered => None,
            Valuation::Market { value, quote_at } => {
                assert_eq!(quote_at, AT);
                Some(value.amount().to_string())
            }
        }
    }

    #[test]
    fn a_product_is_rounded_once_and_a_tie_goes_away_from_zero() {
        for (quantity, price, expected) in [
            ("0.5", "88250.5", "44125.25"),
            // A half of a cent, over an odd cent and over an even one.
            ("0.5", "0.03", "0.02"),
            ("0.5", "0.05", "0.03"),
            // The least under the tie and over it: `Decimal`'s own product would round both to it.
            ("0.499999999999999999", "0.05", "0.02"),
            ("0.500000000000000001", "0.05", "0.03"),
            ("0", "88250.5", "0.00"),
        ] {
            let value = value(quantity, decimal(price));
            assert_eq!(value.as_deref(), Some(expected), "{quantity} at {price}");
        }
    }

    #[test]
    fn a_product_that_no_value_holds_falls_back_and_the_largest_that_one_does_is_kept() {
        let most = "999999999999999999.99";
        assert_eq!(value(most, Decimal::ONE).as_deref(), Some(most));
        // Rounded, it is 10^18.
        assert_eq!(value("999999999999999999.995", Decimal::ONE), None);
        assert_eq!(value("1000000000", decimal("1000000000")), None);
        let widest = "999999999999999999";
        assert_eq!(value(widest, decimal(widest)), None);
    }

    #[test]
    fn a_price_that_no_unit_price_holds_falls_back() {
        for price in [
            Decimal::MAX,
            Decimal::NEGATIVE_ONE,
            Decimal::new(1, 19),
            decimal("1000000000000000000"),
        ] {
            assert_eq!(value("0", price), None, "{price}");
        }
    }

    #[test]
    fn only_a_price_that_values_an_investment_is_owed_to_its_source() {
        let [priced, beyond, unheld] = [(); 3].map(|()| InstrumentId::generate());
        let source = |source| Attribution {
            source,
            ..FAKE_MARKET_SOURCE
        };
        let quoted_by = |instrument, price, owed| InstrumentPrice {
            attributions: vec![source(owed)],
            ..quoted(instrument, price)
        };
        let prices = [
            quoted_by(unheld, Decimal::ONE, "unheld"),
            quoted_by(beyond, Decimal::MAX, "beyond"),
            quoted_by(priced, Decimal::ONE, "priced"),
        ];
        let held = [None, Some(beyond), Some(priced)].map(|held| holding_of("1", held));

        let owed: Vec<_> = owed_to(held.iter(), &prices).copied().collect();

        assert_eq!(owed, [source("priced")]);
    }

    #[test]
    fn an_investment_takes_the_price_of_its_own_instrument_alone() {
        let [followed, other] = [(); 2].map(|()| InstrumentId::generate());
        let prices = [quoted(other, decimal("7")), quoted(followed, decimal("5"))];
        let valued = |instrument| Valuation::of(&holding_of("1", instrument), &prices);
        let market = Valuation::Market {
            value: Value::new(decimal("5")).unwrap(),
            quote_at: AT,
        };
        assert_eq!(valued(Some(followed)), market);
        assert_eq!(valued(Some(InstrumentId::generate())), Valuation::Entered);
        assert_eq!(valued(None), Valuation::Entered);
    }
}
