//! `MovementKind`: what happened to an investment, and what each kind carries (BAR-22 spec §3.7).

use barras_kernel::fixed_code::FixedCode;
use rust_decimal::Decimal;

use crate::domain::asset_class::AssetClass;

/// What happened to an investment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MovementKind {
    Buy,
    Sell,
    /// Tells the unit price alone, until market quotes value an investment.
    PriceUpdate,
    Dividend,
    Deposit,
    Withdrawal,
    Interest,
}

/// What a movement of a kind carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MovementShape {
    /// A quantity and its unit price.
    Trade,
    /// A unit price.
    Price,
    /// An amount of money.
    Cash,
}

impl MovementKind {
    /// Whether an investment of `class` takes a movement of this kind.
    pub fn takes(self, class: AssetClass) -> bool {
        match self {
            Self::Buy | Self::Sell | Self::PriceUpdate => {
                matches!(class, AssetClass::Crypto | AssetClass::Stocks)
            }
            Self::Dividend => class == AssetClass::Stocks,
            Self::Deposit | Self::Withdrawal | Self::Interest => class == AssetClass::Bank,
        }
    }

    /// What a movement of this kind adds to the account it names when it moves `amount`: a buy and a
    /// deposit take it out, below 0, and a sell and a withdrawal bring it. `None` for the kinds that
    /// name no account: what they say never left one nor reached one (BAR-114 plan R5).
    pub fn net(self, amount: Decimal) -> Option<Decimal> {
        match self {
            Self::Buy | Self::Deposit => Some(-amount),
            Self::Sell | Self::Withdrawal => Some(amount),
            Self::PriceUpdate | Self::Dividend | Self::Interest => None,
        }
    }

    pub fn shape(self) -> MovementShape {
        match self {
            Self::Buy | Self::Sell => MovementShape::Trade,
            Self::PriceUpdate => MovementShape::Price,
            Self::Dividend | Self::Deposit | Self::Withdrawal | Self::Interest => {
                MovementShape::Cash
            }
        }
    }
}

impl FixedCode for MovementKind {
    const ALL: &'static [Self] = &[
        Self::Buy,
        Self::Sell,
        Self::PriceUpdate,
        Self::Dividend,
        Self::Deposit,
        Self::Withdrawal,
        Self::Interest,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Buy => "buy",
            Self::Sell => "sell",
            Self::PriceUpdate => "price_update",
            Self::Dividend => "dividend",
            Self::Deposit => "deposit",
            Self::Withdrawal => "withdrawal",
            Self::Interest => "interest",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    use AssetClass::{Bank, Crypto, Stocks};
    use MovementKind::{Buy, Deposit, Dividend, Interest, PriceUpdate, Sell, Withdrawal};

    /// The table of the BAR-22 spec §3.7, written out: each kind, the classes that take it and
    /// what it carries.
    const TABLE: [(MovementKind, &[AssetClass], MovementShape); 7] = [
        (Buy, &[Crypto, Stocks], MovementShape::Trade),
        (Sell, &[Crypto, Stocks], MovementShape::Trade),
        (PriceUpdate, &[Crypto, Stocks], MovementShape::Price),
        (Dividend, &[Stocks], MovementShape::Cash),
        (Deposit, &[Bank], MovementShape::Cash),
        (Withdrawal, &[Bank], MovementShape::Cash),
        (Interest, &[Bank], MovementShape::Cash),
    ];

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<MovementKind>(
            &[
                "buy",
                "sell",
                "price_update",
                "dividend",
                "deposit",
                "withdrawal",
                "interest",
            ],
            "transfer",
        );
    }

    #[test]
    fn each_kind_is_taken_by_the_classes_of_its_row_alone() {
        for (kind, classes, _) in TABLE {
            for class in [Crypto, Stocks, Bank] {
                assert_eq!(
                    kind.takes(class),
                    classes.contains(&class),
                    "{kind:?} on {class:?}"
                );
            }
        }
    }

    #[test]
    fn each_kind_carries_the_shape_of_its_row() {
        for (kind, _, shape) in TABLE {
            assert_eq!(kind.shape(), shape, "{kind:?}");
        }
    }
}
