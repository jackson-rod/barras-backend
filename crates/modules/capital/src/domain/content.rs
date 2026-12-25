//! `Content`: what the app sent to make a record, as the one text a repeat is told by (ADR-0056;
//! BAR-116 plan R4).

use std::fmt::{self, Display, Write};

use barras_kernel::fixed_code::FixedCode;
use time::OffsetDateTime;

use crate::domain::account::NewAccount;
use crate::domain::category_choice::CategoryChoice;
use crate::domain::claim::RecordKind;
use crate::domain::draft::DraftId;
use crate::domain::investment::{InvestmentId, NewInvestment};
use crate::domain::movement::{MovementFigures, NewMovement};
use crate::domain::movement_account::NamedAccount;
use crate::domain::transaction::TransactionDetails;
use crate::domain::transfer::NewTransfer;

/// What was sent, written from its parsed values, so that `5` and `5.00` are one content: a line
/// for each field that was there, with the length of its value, so that no two contents make one
/// text. The store keeps its digest alone.
///
/// Every text here is pinned by a test: an instance that wrote one another way would refuse the
/// honest repeat of a record that another made.
///
/// It says what a person earned, spent and wrote, so `Debug` hides it, and it has no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Content {
    kind: RecordKind,
    text: String,
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Content({:?}, ******)", self.kind)
    }
}

impl Content {
    /// An income or an expense as sent, its date not yet cut to the clock.
    pub fn of_transaction(details: &TransactionDetails) -> Self {
        let (code, own) = match details.category {
            CategoryChoice::Default(category) => (Some(category.code()), None),
            CategoryChoice::Own { id, .. } => (None, Some(id)),
        };
        Self::of(RecordKind::Transaction)
            .field("account", details.account)
            .field("kind", details.kind().code())
            .field("amount", details.amount.amount())
            .optional("category", code)
            .optional("own_category", own)
            .field("occurred_at", instant(details.occurred_at))
            .optional("note", details.note.as_ref().map(|note| note.as_str()))
    }

    /// The confirmation of a draft as sent: its transaction, and the draft its path named, so that
    /// one id confirms one draft, and no draft's is that of a transaction recorded by hand.
    pub fn of_confirmation(draft: DraftId, details: &TransactionDetails) -> Self {
        Self::of_transaction(details).field("draft", draft)
    }

    /// A transfer as sent.
    pub fn of_transfer(new: &NewTransfer) -> Self {
        Self::of(RecordKind::Transfer)
            .field("from", new.accounts.from())
            .field("to", new.accounts.to())
            .field("sent", new.sent.amount())
            .optional("received", new.received.map(|received| received.amount()))
            .field("occurred_at", instant(new.occurred_at))
            .optional("note", new.note.as_ref().map(|note| note.as_str()))
    }

    /// An account as sent.
    pub fn of_account(new: &NewAccount) -> Self {
        Self::of(RecordKind::Account)
            .field("name", new.name.as_str())
            .field("kind", new.kind.code())
            .optional("institution", new.institution.map(FixedCode::code))
            .field("currency", new.currency.as_str())
            .field("balance", new.balance.amount())
    }

    /// An investment as sent, with the instrument it asked to follow.
    pub fn of_investment(new: &NewInvestment) -> Self {
        Self::of(RecordKind::Investment)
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
    ) -> Self {
        let (quantity, unit_price, amount) = match new.figures() {
            MovementFigures::Trade {
                quantity,
                unit_price,
            } => (Some(quantity), Some(unit_price), None),
            MovementFigures::Price { unit_price } => (None, Some(unit_price), None),
            MovementFigures::Cash { amount } => (None, None, Some(amount)),
        };
        let moved = account.and_then(|named| named.amount);
        Self::of(RecordKind::Movement)
            .field("investment", investment)
            .field("kind", new.kind().code())
            .optional("quantity", quantity.map(|quantity| quantity.decimal()))
            .optional("unit_price", unit_price.map(|price| price.decimal()))
            .optional("amount", amount.map(|amount| amount.amount()))
            .field("occurred_at", instant(new.occurred_at()))
            .optional("account", account.map(|named| named.id))
            .optional("account_amount", moved.map(|amount| amount.amount()))
    }

    pub fn kind(&self) -> RecordKind {
        self.kind
    }

    /// The text, for the store to digest and for nothing else.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    fn of(kind: RecordKind) -> Self {
        let text = String::new();
        Self { kind, text }.field("record", kind.code())
    }

    fn field(mut self, name: &str, value: impl Display) -> Self {
        let value = value.to_string();
        // Writing to a `String` never fails.
        let _ = writeln!(self.text, "{name}:{}={value}", value.len());
        self
    }

    fn optional(self, name: &str, value: Option<impl Display>) -> Self {
        match value {
            Some(value) => self.field(name, value),
            None => self,
        }
    }
}

/// An instant as its microseconds since 1970, whatever the offset it was sent with. It is not
/// written as a date: `to_offset` panics on the last hours of the calendar, which an app may send.
fn instant(at: OffsetDateTime) -> i128 {
    at.truncate_to_microsecond().unix_timestamp_nanos() / 1_000
}

#[cfg(test)]
mod tests {
    use barras_kernel::{Currency, ExpenseCategory, Institution, InstrumentId};
    use time::UtcOffset;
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
            Content::of_transaction(&lunch()).as_str(),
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
            Content::of_transaction(&own).as_str(),
            "record:11=transaction\n\
             account:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b\n\
             kind:6=income\n\
             amount:8=25000.50\n\
             own_category:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c\n\
             occurred_at:16=1768066200123456\n"
        );
    }

    #[test]
    fn the_text_of_a_confirmation_is_its_transaction_s_and_its_draft() {
        let draft = DraftId::parse(CATEGORY).unwrap();
        let confirmation = Content::of_confirmation(draft, &lunch());
        assert_eq!(confirmation.kind(), RecordKind::Transaction);
        assert_eq!(
            confirmation.as_str(),
            format!(
                "{}draft:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c\n",
                Content::of_transaction(&lunch()).as_str()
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
            Content::of_transfer(&cambio()).as_str(),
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
            Content::of_transfer(&within).as_str(),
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
                Content::of_movement(investment, &new, account).as_str(),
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
            Content::of_account(&card).as_str(),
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
            Content::of_account(&cash).as_str(),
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
            Content::of_investment(&coins).as_str(),
            format!("{bare}instrument:36=0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c\n")
        );
        let unlinked = NewInvestment {
            instrument: None,
            ..coins
        };
        assert_eq!(Content::of_investment(&unlinked).as_str(), bare);
    }

    #[test]
    fn the_same_values_written_another_way_are_one_content() {
        let bogota = lunch();
        let rewritten = TransactionDetails {
            amount: amount("25000.50"),
            occurred_at: datetime!(2026-01-10 17:30:00.123456789 UTC),
            ..bogota.clone()
        };
        assert_eq!(
            Content::of_transaction(&bogota),
            Content::of_transaction(&rewritten)
        );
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
            assert_ne!(
                Content::of_transaction(&sent),
                Content::of_transaction(&other)
            );
        }
    }

    // A value that spells the end of its line and the start of another stays one value.
    #[test]
    fn no_value_passes_for_two_fields() {
        let one = Content::of(RecordKind::Account).field("name", "a\ncity:1=b");
        let two = Content::of(RecordKind::Account)
            .field("name", "a")
            .field("city", "b");
        assert_ne!(one, two);
    }

    #[test]
    fn the_ends_of_what_time_holds_are_written_without_a_panic() {
        for (end, offset) in [
            (time::PrimitiveDateTime::MAX, -5),
            (time::PrimitiveDateTime::MIN, 5),
        ] {
            let at = end.assume_offset(UtcOffset::from_hms(offset, 0, 0).unwrap());
            assert_eq!(
                instant(at),
                at.unix_timestamp_nanos().div_euclid(1_000),
                "{at}"
            );
        }
    }

    #[test]
    fn debug_hides_the_text() {
        let shown = format!("{:?}", Content::of_transaction(&lunch()));
        assert_eq!(shown, "Content(Transaction, ******)");
    }
}
