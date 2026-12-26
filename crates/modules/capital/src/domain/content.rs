//! What the app sent to make each of capital's records, as the kernel's `Content` (ADR-0056;
//! BAR-116 plan R4). Every text here is pinned by a test.

use barras_kernel::claim::instant;
use barras_kernel::fixed_code::FixedCode;

use crate::domain::account::NewAccount;
use crate::domain::category_choice::CategoryChoice;
use crate::domain::claim::{Content, RecordKind};
use crate::domain::draft::DraftId;
use crate::domain::investment::{InvestmentId, NewInvestment};
use crate::domain::movement::{MovementFigures, NewMovement};
use crate::domain::movement_account::NamedAccount;
use crate::domain::transaction::TransactionDetails;
use crate::domain::transfer::NewTransfer;

/// An income or an expense as sent, its date not yet cut to the clock.
pub fn of_transaction(details: &TransactionDetails) -> Content {
    let (code, own) = match details.category {
        CategoryChoice::Default(category) => (Some(category.code()), None),
        CategoryChoice::Own { id, .. } => (None, Some(id)),
    };
    Content::of(RecordKind::Transaction)
        .field("account", details.account)
        .field("kind", details.kind().code())
        .field("amount", details.amount.amount())
        .optional("category", code)
        .optional("own_category", own)
        .field("occurred_at", instant(details.occurred_at))
        .optional("note", details.note.as_ref().map(|note| note.as_str()))
}

/// An income or an expense recorded by hand as sent, with whether it repeats every month. That line
/// is there only when it does, so that what an older app sent keeps its text.
pub fn of_recording(details: &TransactionDetails, repeats_monthly: bool) -> Content {
    of_transaction(details).optional("repeats_monthly", repeats_monthly.then_some(true))
}

/// The confirmation of a draft as sent: its transaction, and the draft its path named, so that
/// one id confirms one draft, and no draft's is that of a transaction recorded by hand.
pub fn of_confirmation(draft: DraftId, details: &TransactionDetails) -> Content {
    of_transaction(details).field("draft", draft)
}

/// A transfer as sent.
pub fn of_transfer(new: &NewTransfer) -> Content {
    Content::of(RecordKind::Transfer)
        .field("from", new.accounts.from())
        .field("to", new.accounts.to())
        .field("sent", new.sent.amount())
        .optional("received", new.received.map(|received| received.amount()))
        .field("occurred_at", instant(new.occurred_at))
        .optional("note", new.note.as_ref().map(|note| note.as_str()))
}

/// An account as sent.
pub fn of_account(new: &NewAccount) -> Content {
    Content::of(RecordKind::Account)
        .field("name", new.name.as_str())
        .field("kind", new.kind.code())
        .optional("institution", new.institution.map(FixedCode::code))
        .field("currency", new.currency.as_str())
        .field("balance", new.balance.amount())
}

/// An investment as sent, with the instrument it asked to follow.
pub fn of_investment(new: &NewInvestment) -> Content {
    Content::of(RecordKind::Investment)
        .field("name", new.name.as_str())
        .field("class", new.class.code())
        .field("institution", new.institution.code())
        .field("currency", new.currency.as_str())
        .optional("instrument", new.instrument)
}

/// A movement as sent, of the investment its path named, with the account it named.
pub fn of_movement(
    investment: InvestmentId,
    new: &NewMovement,
    account: Option<NamedAccount>,
) -> Content {
    let (quantity, unit_price, amount) = match new.figures() {
        MovementFigures::Trade {
            quantity,
            unit_price,
        } => (Some(quantity), Some(unit_price), None),
        MovementFigures::Price { unit_price } => (None, Some(unit_price), None),
        MovementFigures::Cash { amount } => (None, None, Some(amount)),
    };
    let moved = account.and_then(|named| named.amount);
    Content::of(RecordKind::Movement)
        .field("investment", investment)
        .field("kind", new.kind().code())
        .optional("quantity", quantity.map(|quantity| quantity.decimal()))
        .optional("unit_price", unit_price.map(|price| price.decimal()))
        .optional("amount", amount.map(|amount| amount.amount()))
        .field("occurred_at", instant(new.occurred_at()))
        .optional("account", account.map(|named| named.id))
        .optional("account_amount", moved.map(|amount| amount.amount()))
}

#[cfg(test)]
mod tests {
    use barras_kernel::{Currency, ExpenseCategory, Institution, InstrumentId};
    use time::macros::datetime;

    use super::*;
    use crate::domain::account::AccountId;
    use crate::domain::account_kind::AccountKind;
    use crate::domain::amount::Amount;
    use crate::domain::asset_class::AssetClass;
    use crate::domain::balance::Balance;
    use crate::domain::category::CategoryId;
    use crate::domain::category_choice::DefaultCategory;
    use crate::domain::movement_kind::MovementKind;
    use crate::domain::name::Name;
    use crate::domain::note::Note;
    use crate::domain::quantity::{Quantity, UnitPrice};
    use crate::domain::transaction_kind::TransactionKind;
    use crate::domain::transfer::TransferAccounts;

    const ACCOUNT: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b";
    const CATEGORY: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c";

    fn amount(text: &str) -> Amount {
        Amount::new(text.parse().unwrap()).unwrap()
    }

    fn lunch() -> TransactionDetails {
        TransactionDetails {
            account: AccountId::parse(ACCOUNT).unwrap(),
            amount: amount("25000.5"),
            category: CategoryChoice::Default(DefaultCategory::Expense(ExpenseCategory::Dining)),
            occurred_at: datetime!(2026-01-10 12:30:00.123456 -5),
            note: Some(Note::parse("Año nuevo").unwrap()),
        }
    }

    #[test]
    fn the_text_of_a_transaction_is_pinned() {
        assert_eq!(
            of_transaction(&lunch()).as_str(),
            "record:11=transaction\n\
             account:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b\n\
             kind:7=expense\n\
             amount:8=25000.50\n\
             category:6=dining\n\
             occurred_at:16=1768066200123456\n\
             note:10=Año nuevo\n"
        );
        let own = TransactionDetails {
            category: CategoryChoice::Own {
                id: CategoryId::parse(CATEGORY).unwrap(),
                kind: TransactionKind::Income,
            },
            note: None,
            ..lunch()
        };
        assert_eq!(
            of_transaction(&own).as_str(),
            "record:11=transaction\n\
             account:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b\n\
             kind:6=income\n\
             amount:8=25000.50\n\
             own_category:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c\n\
             occurred_at:16=1768066200123456\n"
        );
    }

    #[test]
    fn the_text_of_a_recording_says_that_it_repeats_only_when_it_does() {
        let alone = of_transaction(&lunch());
        assert_eq!(of_recording(&lunch(), false).as_str(), alone.as_str());
        assert_eq!(
            of_recording(&lunch(), true).as_str(),
            format!("{}repeats_monthly:4=true\n", alone.as_str())
        );
    }

    #[test]
    fn the_text_of_a_confirmation_is_its_transaction_s_and_its_draft() {
        let draft = DraftId::parse(CATEGORY).unwrap();
        let confirmation = of_confirmation(draft, &lunch());
        assert_eq!(confirmation.kind(), RecordKind::Transaction);
        assert_eq!(
            confirmation.as_str(),
            format!(
                "{}draft:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c\n",
                of_transaction(&lunch()).as_str()
            )
        );
    }

    fn cambio() -> NewTransfer {
        let id = |text| AccountId::parse(text).unwrap();
        NewTransfer {
            accounts: TransferAccounts::new(id(ACCOUNT), id(CATEGORY)).unwrap(),
            sent: amount("2.5"),
            received: Some(amount("10000")),
            occurred_at: datetime!(2026-01-10 17:30 UTC),
            note: Some(Note::parse("Cambio").unwrap()),
        }
    }

    #[test]
    fn the_text_of_a_transfer_is_pinned() {
        assert_eq!(
            of_transfer(&cambio()).as_str(),
            "record:8=transfer\n\
             from:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b\n\
             to:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c\n\
             sent:4=2.50\n\
             received:8=10000.00\n\
             occurred_at:16=1768066200000000\n\
             note:6=Cambio\n"
        );
        let within = NewTransfer {
            received: None,
            note: None,
            ..cambio()
        };
        assert_eq!(
            of_transfer(&within).as_str(),
            "record:8=transfer\n\
             from:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b\n\
             to:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c\n\
             sent:4=2.50\n\
             occurred_at:16=1768066200000000\n"
        );
    }

    fn movement(kind: MovementKind, figures: MovementFigures) -> NewMovement {
        NewMovement::new(kind, datetime!(2026-01-10 17:30 UTC), figures).unwrap()
    }

    #[test]
    fn the_text_of_a_movement_of_each_shape_is_pinned() {
        let investment = InvestmentId::parse(CATEGORY).unwrap();
        let account = AccountId::parse(ACCOUNT).unwrap();
        let unit_price = UnitPrice::parse("60000.10").unwrap();
        let trade = MovementFigures::Trade {
            quantity: Quantity::parse("0.50").unwrap(),
            unit_price,
        };
        let price = MovementFigures::Price { unit_price };
        let cash = MovementFigures::Cash {
            amount: amount("50"),
        };
        let named = |amount| {
            Some(NamedAccount {
                id: account,
                amount,
            })
        };
        for (new, account, figures, after) in [
            (
                movement(MovementKind::Buy, trade),
                named(Some(amount("7"))),
                "kind:3=buy\nquantity:3=0.5\nunit_price:7=60000.1\n",
                "account:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b\naccount_amount:4=7.00\n",
            ),
            (
                movement(MovementKind::PriceUpdate, price),
                None,
                "kind:12=price_update\nunit_price:7=60000.1\n",
                "",
            ),
            (
                movement(MovementKind::Deposit, cash),
                named(None),
                "kind:7=deposit\namount:5=50.00\n",
                "account:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b\n",
            ),
        ] {
            assert_eq!(
                of_movement(investment, &new, account).as_str(),
                format!(
                    "record:8=movement\n\
                     investment:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c\n\
                     {figures}occurred_at:16=1768066200000000\n{after}"
                )
            );
        }
    }

    #[test]
    fn the_text_of_an_account_is_pinned_and_holds_no_id() {
        let card = NewAccount {
            id: AccountId::parse(ACCOUNT).unwrap(),
            name: Name::parse("Visa").unwrap(),
            kind: AccountKind::CreditCard,
            institution: Some(Institution::Nu),
            currency: Currency::COP,
            balance: Balance::new("-400000.5".parse().unwrap()).unwrap(),
        };
        assert_eq!(
            of_account(&card).as_str(),
            "record:7=account\n\
             name:4=Visa\n\
             kind:11=credit_card\n\
             institution:2=nu\n\
             currency:3=COP\n\
             balance:10=-400000.50\n"
        );
        let cash = NewAccount {
            kind: AccountKind::Cash,
            institution: None,
            balance: Balance::new("0".parse().unwrap()).unwrap(),
            ..card
        };
        assert_eq!(
            of_account(&cash).as_str(),
            "record:7=account\n\
             name:4=Visa\n\
             kind:4=cash\n\
             currency:3=COP\n\
             balance:4=0.00\n"
        );
    }

    #[test]
    fn the_text_of_an_investment_is_pinned_and_holds_no_id() {
        let coins = NewInvestment {
            id: InvestmentId::parse(ACCOUNT).unwrap(),
            name: Name::parse("Bitcoin").unwrap(),
            class: AssetClass::Crypto,
            institution: Institution::Binance,
            currency: Currency::USD,
            instrument: Some(InstrumentId::parse(CATEGORY).unwrap()),
        };
        let bare = "record:10=investment\n\
                    name:7=Bitcoin\n\
                    class:6=crypto\n\
                    institution:7=binance\n\
                    currency:3=USD\n";
        assert_eq!(
            of_investment(&coins).as_str(),
            format!("{bare}instrument:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c\n")
        );
        let unlinked = NewInvestment {
            instrument: None,
            ..coins
        };
        assert_eq!(of_investment(&unlinked).as_str(), bare);
    }

    #[test]
    fn the_same_values_written_another_way_are_one_content() {
        let bogota = lunch();
        let rewritten = TransactionDetails {
            amount: amount("25000.50"),
            occurred_at: datetime!(2026-01-10 17:30:00.123456789 UTC),
            ..bogota.clone()
        };
        assert_eq!(of_transaction(&bogota), of_transaction(&rewritten));
    }

    #[test]
    fn a_change_of_any_field_is_another_content() {
        let sent = lunch();
        let changes: [fn(&mut TransactionDetails); 5] = [
            |details| details.account = AccountId::parse(CATEGORY).unwrap(),
            |details| details.amount = amount("25000.51"),
            |details| {
                let other = DefaultCategory::Expense(ExpenseCategory::Other);
                details.category = CategoryChoice::Default(other);
            },
            |details| details.occurred_at += time::Duration::microseconds(1),
            |details| details.note = None,
        ];
        for change in changes {
            let mut other = sent.clone();
            change(&mut other);
            assert_ne!(of_transaction(&sent), of_transaction(&other));
        }
    }

    #[test]
    fn debug_hides_the_text() {
        let shown = format!("{:?}", of_transaction(&lunch()));
        assert_eq!(shown, "Content(Transaction, ******)");
    }
}
