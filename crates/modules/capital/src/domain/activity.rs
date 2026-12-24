//! `Activity`: a movement, a transaction or a transfer as Home's latest activity shows it, with what
//! says where it happened (BAR-22 spec §3.11; BAR-26 plan R2; BAR-43 spec §3.8; BAR-114 plan R10).

use std::cmp::Reverse;

use barras_kernel::Currency;
use time::OffsetDateTime;

use crate::domain::account::AccountId;
use crate::domain::amount::{Amount, Value};
use crate::domain::asset_class::AssetClass;
use crate::domain::category_choice::CategoryChoice;
use crate::domain::investment::InvestmentId;
use crate::domain::movement::{Movement, MovementFigures};
use crate::domain::name::Name;
use crate::domain::quantity::Quantity;
use crate::domain::transaction::TransactionId;
use crate::domain::transfer::{MovedMoney, TransferId};

/// How many movements, transactions and transfers the latest activity shows, together.
pub const ACTIVITY_LIMIT: usize = 10;

/// One of the latest things a person did with their money.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activity {
    Movement(MovementActivity),
    Transaction(TransactionActivity),
    Transfer(TransferActivity),
}

/// The newest [`ACTIVITY_LIMIT`] of the three, newest first: by when each happened, then by id. It needs
/// that many of the newest of each, in any order.
pub fn latest(
    movements: Vec<MovementActivity>,
    transactions: Vec<TransactionActivity>,
    transfers: Vec<TransferActivity>,
) -> Vec<Activity> {
    let movements = movements.into_iter().map(Activity::Movement);
    let transactions = transactions.into_iter().map(Activity::Transaction);
    let transfers = transfers.into_iter().map(Activity::Transfer);
    let mut activity: Vec<Activity> = movements.chain(transactions).chain(transfers).collect();
    activity.sort_by_key(|one| Reverse(one.place()));
    activity.truncate(ACTIVITY_LIMIT);
    activity
}

impl Activity {
    /// Where it stands among the others: no two share an id, whatever their kinds.
    fn place(&self) -> impl Ord + use<> {
        match self {
            Self::Movement(done) => (done.movement.occurred_at(), done.movement.id().as_uuid()),
            Self::Transaction(done) => (done.occurred_at, done.id.as_uuid()),
            Self::Transfer(done) => (done.occurred_at, done.id.as_uuid()),
        }
    }
}

/// An income or an expense, and what its account is called today. It has no note: Home shows none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionActivity {
    pub id: TransactionId,
    /// Its account, which may be archived.
    pub account: AccountId,
    pub account_name: Name,
    /// It carries the transaction's kind.
    pub category: CategoryChoice,
    pub amount: Amount,
    /// Its account's.
    pub currency: Currency,
    pub occurred_at: OffsetDateTime,
}

/// A transfer, and what its accounts are called today. It has no note, as a transaction has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferActivity {
    pub id: TransferId,
    /// Its accounts, which may be archived, and what left one and reached the other.
    pub money: MovedMoney,
    pub from_name: Name,
    pub to_name: Name,
    /// Its accounts'.
    pub sent_currency: Currency,
    pub received_currency: Currency,
    pub occurred_at: OffsetDateTime,
}

/// A movement, and what its investment is today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovementActivity {
    pub movement: Movement,
    pub investment: InvestmentId,
    pub name: Name,
    pub class: AssetClass,
    pub currency: Currency,
}

impl MovementActivity {
    /// The money the movement moved (`MovementFigures::worth`).
    pub fn amount(&self) -> Option<Value> {
        self.movement.figures().worth()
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
    use time::Duration;

    use super::*;
    use crate::application::tests::{buy, expense, money, name, price_update, sell};
    use crate::domain::movement::{MovementId, NewMovement};
    use crate::domain::movement_kind::MovementKind;
    use crate::domain::transfer::TransferAccounts;

    const AT: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn moved(movement: NewMovement) -> MovementActivity {
        let at = movement.occurred_at();
        MovementActivity {
            movement: movement.record(MovementId::generate(), at),
            investment: InvestmentId::generate(),
            name: name("BTC"),
            class: AssetClass::Crypto,
            currency: Currency::USD,
        }
    }

    fn bought(minute: i64) -> MovementActivity {
        moved(buy("1", "2", AT + Duration::minutes(minute)))
    }

    fn spent(minute: i64) -> TransactionActivity {
        let account = AccountId::generate();
        let details = expense(account, 250, AT + Duration::minutes(minute));
        TransactionActivity {
            id: TransactionId::generate(),
            account,
            account_name: name("Billetera"),
            category: details.category,
            amount: details.amount,
            currency: Currency::COP,
            occurred_at: details.occurred_at,
        }
    }

    fn sent(minute: i64) -> TransferActivity {
        let amount = spent(minute).amount;
        let accounts = TransferAccounts::new(AccountId::generate(), AccountId::generate());
        TransferActivity {
            id: TransferId::generate(),
            money: MovedMoney {
                accounts: accounts.unwrap(),
                sent: amount,
                received: amount,
            },
            from_name: name("Ahorros"),
            to_name: name("Tarjeta"),
            sent_currency: Currency::COP,
            received_currency: Currency::COP,
            occurred_at: AT + Duration::minutes(minute),
        }
    }

    #[test]
    fn the_latest_of_the_three_come_newest_first_and_no_more_than_the_limit() {
        // One of each every three minutes: a movement, then a transaction, then a transfer.
        let movements: Vec<_> = (0..10).map(|n| bought(3 * n)).collect();
        let transactions: Vec<_> = (0..10).map(|n| spent(3 * n + 1)).collect();
        let transfers: Vec<_> = (0..10).map(|n| sent(3 * n + 2)).collect();
        let newest: Vec<_> = (6..10)
            .rev()
            .flat_map(|n| {
                [
                    Activity::Transfer(transfers[n].clone()),
                    Activity::Transaction(transactions[n].clone()),
                    Activity::Movement(movements[n].clone()),
                ]
            })
            .take(ACTIVITY_LIMIT)
            .collect();
        assert_eq!(latest(movements, transactions, transfers), newest);
    }

    #[test]
    fn the_latest_of_one_kind_fill_what_the_others_leave() {
        let movements: Vec<_> = (0..10).map(bought).collect();
        let older = spent(-1);
        let newest: Vec<_> = movements.iter().rev().cloned().collect();
        let newest: Vec<_> = newest.into_iter().map(Activity::Movement).collect();
        assert_eq!(
            latest(movements, vec![older.clone()], vec![sent(-2)]),
            newest
        );
        assert_eq!(
            latest(vec![], vec![older.clone()], vec![]),
            [Activity::Transaction(older)]
        );
        assert_eq!(latest(vec![], vec![], vec![]), []);
    }

    #[test]
    fn at_one_instant_the_larger_id_comes_first_whatever_its_kind() {
        // Each id is larger than those made before it.
        let (first, second, third, fourth) = (spent(0), bought(0), spent(0), sent(0));
        assert_eq!(
            latest(
                vec![second.clone()],
                vec![first.clone(), third.clone()],
                vec![fourth.clone()]
            ),
            [
                Activity::Transfer(fourth),
                Activity::Transaction(third),
                Activity::Movement(second),
                Activity::Transaction(first),
            ]
        );
    }

    /// Its amount and its quantity, as numbers are written.
    fn shown(movement: NewMovement) -> (Option<String>, Option<String>) {
        let activity = moved(movement);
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
