//! `Activity`: a movement as Home's latest activity shows it, with what says where it happened
//! (BAR-22 spec §3.11; BAR-26 plan R2).

use barras_kernel::Currency;

use crate::domain::amount::Value;
use crate::domain::asset_class::AssetClass;
use crate::domain::holding;
use crate::domain::investment::InvestmentId;
use crate::domain::movement::{Movement, MovementFigures};
use crate::domain::name::Name;
use crate::domain::quantity::Quantity;

/// How many movements the latest activity shows.
pub const ACTIVITY_LIMIT: usize = 10;

/// A movement, and what its investment is today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub movement: Movement,
    pub investment: InvestmentId,
    pub name: Name,
    pub class: AssetClass,
    pub currency: Currency,
}

impl Activity {
    /// The money the movement moved: its amount, or what its quantity was worth at its unit
    /// price, rounded. `None` when no value holds that: a trade is accepted by the holding it
    /// leaves, so one alone may pass it.
    pub fn amount(&self) -> Option<Value> {
        match self.movement.figures() {
            MovementFigures::Trade {
                quantity,
                unit_price,
            } => holding::value(quantity.into(), unit_price).ok(),
            MovementFigures::Cash { amount } => Some(amount.into()),
            MovementFigures::Price { .. } => None,
        }
    }

    /// How many units it moved; `None` for one of money.
    pub fn quantity(&self) -> Option<Quantity> {
        match self.movement.figures() {
            MovementFigures::Trade { quantity, .. } => Some(quantity),
            MovementFigures::Cash { .. } | MovementFigures::Price { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;

    use super::*;
    use crate::application::tests::{buy, money, name, price_update, sell};
    use crate::domain::movement::{MovementId, NewMovement};
    use crate::domain::movement_kind::MovementKind;

    const AT: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    /// Its amount and its quantity, as numbers are written.
    fn shown(movement: NewMovement) -> (Option<String>, Option<String>) {
        let activity = Activity {
            movement: movement.record(MovementId::generate(), AT),
            investment: InvestmentId::generate(),
            name: name("BTC"),
            class: AssetClass::Crypto,
            currency: Currency::USD,
        };
        (
            activity.amount().map(|amount| amount.amount().to_string()),
            activity
                .quantity()
                .map(|quantity| quantity.decimal().to_string()),
        )
    }

    fn both(amount: &str, quantity: &str) -> (Option<String>, Option<String>) {
        (Some(amount.to_owned()), Some(quantity.to_owned()))
    }

    #[test]
    fn a_trade_is_worth_its_quantity_at_its_price_rounded() {
        assert_eq!(shown(buy("0.06", "100000.1", AT)), both("6000.01", "0.06"));
        assert_eq!(shown(sell("3", "0.335", AT)), both("1.01", "3"));
        assert_eq!(shown(buy("3", "0", AT)), both("0.00", "3"));
    }

    #[test]
    fn money_moves_its_amount_and_no_quantity() {
        assert_eq!(
            shown(money(MovementKind::Dividend, "12.5", AT)),
            (Some("12.50".to_owned()), None)
        );
    }

    #[test]
    fn a_trade_no_value_holds_shows_its_quantity_alone() {
        let quantity = "999999999999999999";
        assert_eq!(
            shown(buy(quantity, "2", AT)),
            (None, Some(quantity.to_owned()))
        );
    }

    #[test]
    fn a_price_update_moves_nothing() {
        assert_eq!(shown(price_update("5", AT)), (None, None));
    }
}
