//! `Transaction`: money that came into an account or went out of it (BAR-43 spec §3.2).

use barras_kernel::{Currency, Month, Page, PageLimit, TimeZone, define_id};
use time::OffsetDateTime;

use crate::domain::account::AccountId;
use crate::domain::amount::Amount;
use crate::domain::category_choice::{CategoryChoice, CategoryFilter};
use crate::domain::errors::CapitalError;
use crate::domain::note::Note;
use crate::domain::record_key::{self, Keyed, RecordId, RecordKey};
use crate::domain::repetition::RepetitionId;
use crate::domain::transaction_kind::TransactionKind;

define_id!(
    /// Identifies a transaction.
    TransactionId
);

impl RecordId for TransactionId {
    fn read(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

/// What a person says of a transaction, every part of which they may edit. Its kind is its
/// category's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionDetails {
    pub account: AccountId,
    /// In the account's currency.
    pub amount: Amount,
    pub category: CategoryChoice,
    pub occurred_at: OffsetDateTime,
    pub note: Option<Note>,
}

impl TransactionDetails {
    pub fn kind(&self) -> TransactionKind {
        self.category.kind()
    }
}

/// A transaction to record by hand, and the repetition it starts, if its person asked for one
/// (BAR-43 spec §3.17).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTransaction {
    pub details: TransactionDetails,
    /// The id the server gives the repetition.
    pub repetition: Option<RepetitionId>,
}

/// One that starts no repetition.
impl From<TransactionDetails> for NewTransaction {
    fn from(details: TransactionDetails) -> Self {
        Self {
            details,
            repetition: None,
        }
    }
}

/// A transaction, as recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transaction {
    pub id: TransactionId,
    pub details: TransactionDetails,
    /// Its account's, which never changes: the list of accounts lacks an archived one, whose
    /// transactions are still shown.
    pub currency: Currency,
    /// Whether a repetition recorded it. An edit leaves it so.
    pub is_repeated: bool,
}

/// Where a transaction stands among those of its person.
pub type TransactionKey = RecordKey<TransactionId>;

impl Keyed<TransactionId> for Transaction {
    fn key(&self) -> TransactionKey {
        RecordKey::new(self.details.occurred_at, self.id)
    }
}

/// The page that `read` makes of a person's transactions, as `record_key::page_of` says.
pub fn page_of(
    read: Vec<Transaction>,
    limit: PageLimit,
) -> Result<Page<Transaction>, CapitalError> {
    record_key::page_of(read, limit)
}

/// A month as a person lives it: from its first midnight in their time zone to the next month's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthInZone {
    pub month: Month,
    pub zone: TimeZone,
}

/// The transactions a list keeps to: those that meet every part given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransactionFilter {
    pub month: Option<MonthInZone>,
    pub kind: Option<TransactionKind>,
    pub category: Option<CategoryFilter>,
    /// An account of the person's, an archived one included.
    pub account: Option<AccountId>,
}

#[cfg(test)]
mod tests {
    use barras_kernel::ExpenseCategory;
    use rust_decimal::Decimal;

    use super::*;
    use crate::domain::category_choice::DefaultCategory;

    fn transaction() -> Transaction {
        Transaction {
            id: TransactionId::generate(),
            details: TransactionDetails {
                account: AccountId::generate(),
                amount: Amount::new(Decimal::new(123_456, 2)).unwrap(),
                category: CategoryChoice::Default(DefaultCategory::Expense(
                    ExpenseCategory::Groceries,
                )),
                occurred_at: OffsetDateTime::UNIX_EPOCH,
                note: Some(Note::parse("Regalo de Ana").unwrap()),
            },
            currency: Currency::COP,
            is_repeated: false,
        }
    }

    #[test]
    fn its_kind_is_its_category_s() {
        assert_eq!(transaction().details.kind(), TransactionKind::Expense);
    }

    #[test]
    fn debug_hides_the_amount_and_the_note() {
        let shown = format!("{:?}", transaction());
        assert!(shown.contains("Amount(******)"), "{shown}");
        assert!(shown.contains("Note(******)"), "{shown}");
        assert!(
            !shown.contains("1234.56") && !shown.contains("Ana"),
            "{shown}"
        );
    }

    #[test]
    fn a_page_goes_on_from_the_place_of_its_last_transaction() {
        let read = vec![transaction(), transaction()];
        let page = page_of(read.clone(), PageLimit::new(1).unwrap()).unwrap();
        assert_eq!(page.items, read[..1]);
        let next = page.next.unwrap();
        let key = TransactionKey::decode(next.as_str()).unwrap();
        assert_eq!(
            (key.occurred_at(), key.id()),
            (OffsetDateTime::UNIX_EPOCH, read[0].id)
        );
    }
}
