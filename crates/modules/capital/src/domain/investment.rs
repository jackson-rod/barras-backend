//! `Investment`: crypto, stocks or a bank product a person holds (BAR-22 spec §3.5).

use barras_kernel::{Currency, Institution, define_id};
use time::OffsetDateTime;

use crate::domain::amount::Value;
use crate::domain::asset_class::AssetClass;
use crate::domain::name::Name;
use crate::domain::quantity::{HeldQuantity, UnitPrice};

define_id!(
    /// Identifies an investment.
    InvestmentId
);

/// An active investment, as its person sees it. Its quantity, its last price and its value are
/// what its movements give it: no one sets them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Investment {
    pub id: InvestmentId,
    pub name: Name,
    /// Fixed once the investment is created, as its currency is.
    pub class: AssetClass,
    pub institution: Institution,
    pub currency: Currency,
    pub quantity: HeldQuantity,
    /// `None` while none of its movements carries a price.
    pub last_price: Option<UnitPrice>,
    pub value: Value,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// An investment to create. Its institution is any: none is tied to a class, as none is to an
/// account's kind (§3.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInvestment {
    pub id: InvestmentId,
    pub name: Name,
    pub class: AssetClass,
    pub institution: Institution,
    pub currency: Currency,
}

impl NewInvestment {
    /// The investment as it stands once created at `at`: with no movement, so it holds nothing.
    pub fn open(self, at: OffsetDateTime) -> Investment {
        Investment {
            id: self.id,
            name: self.name,
            class: self.class,
            institution: self.institution,
            currency: self.currency,
            quantity: HeldQuantity::ZERO,
            last_price: None,
            value: Value::ZERO,
            created_at: at,
            updated_at: at,
        }
    }
}

/// What a person may change in an investment: its class and its currency are fixed, and its
/// figures follow its movements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvestmentChange {
    pub name: Name,
    pub institution: Institution,
}

impl Investment {
    /// The investment after `change` at `at`.
    pub fn changed(self, change: InvestmentChange, at: OffsetDateTime) -> Self {
        Self {
            name: change.name,
            institution: change.institution,
            updated_at: at,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;
    use time::Duration;

    use super::*;

    const CREATED: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn new() -> NewInvestment {
        NewInvestment {
            id: InvestmentId::generate(),
            name: Name::parse("Bitcoin").unwrap(),
            class: AssetClass::Crypto,
            institution: Institution::Binance,
            currency: Currency::USD,
        }
    }

    #[test]
    fn an_investment_opens_with_what_it_was_given_and_holding_nothing() {
        let new = new();
        let opened = new.clone().open(CREATED);
        assert_eq!(
            opened,
            Investment {
                id: new.id,
                name: new.name,
                class: AssetClass::Crypto,
                institution: Institution::Binance,
                currency: Currency::USD,
                quantity: HeldQuantity::ZERO,
                last_price: None,
                value: Value::ZERO,
                created_at: CREATED,
                updated_at: CREATED,
            }
        );
    }

    #[test]
    fn a_change_sets_the_name_and_the_institution_and_keeps_the_rest() {
        let held = Investment {
            quantity: HeldQuantity::new(Decimal::TWO).unwrap(),
            last_price: Some(UnitPrice::new(Decimal::TEN).unwrap()),
            value: Value::new(Decimal::new(20, 0)).unwrap(),
            ..new().open(CREATED)
        };
        let later = CREATED + Duration::hours(1);
        let change = InvestmentChange {
            name: Name::parse("Bitcoin en Buda").unwrap(),
            institution: Institution::Buda,
        };
        let changed = held.clone().changed(change.clone(), later);
        assert_eq!(
            changed,
            Investment {
                name: change.name,
                institution: Institution::Buda,
                updated_at: later,
                ..held
            }
        );
    }
}
