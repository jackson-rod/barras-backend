//! `Draft`: a transaction that Barras read and its person has not confirmed (BAR-43 spec §3.9;
//! BAR-49 plan R4 to R7). It counts nowhere.

use std::fmt;

use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{Currency, Page, PageLimit, define_id};
use time::{Duration, OffsetDateTime};

use crate::domain::account::AccountId;
use crate::domain::amount::Amount;
use crate::domain::category_choice::CategoryChoice;
use crate::domain::errors::CapitalError;
use crate::domain::fingerprint::Fingerprint;
use crate::domain::merchant::Merchant;
use crate::domain::record_key::{self, Keyed, RecordId, RecordKey};
use crate::domain::transaction::Transaction;
use crate::domain::transaction_kind::TransactionKind;

define_id!(
    /// Identifies a draft. The server makes it, since a reading is told by its fingerprint.
    DraftId
);

impl RecordId for DraftId {
    fn read(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

/// How long a draft waits for its person before what it read is erased.
const WAITS_FOR: Duration = Duration::days(30);

/// How many days before or after a draft's date a transaction like it may be its duplicate.
pub const DUPLICATE_WITHIN_DAYS: i32 = 3;

/// Among how many of the transactions of those days, the newest, it is sought: a page of drafts reads
/// no more for each. Past them only a hint is lost.
pub const DUPLICATE_AMONG: u16 = 1_000;

/// What a draft was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DraftSource {
    /// The text of a photographed receipt.
    Receipt,
    /// A line of a bank's statement.
    Statement,
    /// A payment the phone's wallet told of.
    Wallet,
}

impl FixedCode for DraftSource {
    const ALL: &'static [Self] = &[Self::Receipt, Self::Statement, Self::Wallet];

    fn code(self) -> &'static str {
        match self {
            Self::Receipt => "receipt",
            Self::Statement => "statement",
            Self::Wallet => "wallet",
        }
    }
}

/// Where a draft stands. The first two are open; of the others nothing but the fingerprint is
/// left, and no route shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DraftState {
    /// It holds what was read, and waits for its person.
    Ready,
    /// Too little was read to propose anything.
    Unreadable,
    /// Its person recorded it as a transaction.
    Confirmed,
    /// Its person said no.
    Discarded,
    /// Its person said nothing for `WAITS_FOR`.
    Expired,
}

impl FixedCode for DraftState {
    const ALL: &'static [Self] = &[
        Self::Ready,
        Self::Unreadable,
        Self::Confirmed,
        Self::Discarded,
        Self::Expired,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Unreadable => "unreadable",
            Self::Confirmed => "confirmed",
            Self::Discarded => "discarded",
            Self::Expired => "expired",
        }
    }
}

/// What a source said of which money it was. A category says its kind, so the two never disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadKind {
    Kind(TransactionKind),
    /// The category proposed.
    Category(CategoryChoice),
}

impl ReadKind {
    pub fn kind(self) -> TransactionKind {
        match self {
            Self::Kind(kind) => kind,
            Self::Category(category) => category.kind(),
        }
    }

    pub fn category(self) -> Option<CategoryChoice> {
        match self {
            Self::Kind(_) => None,
            Self::Category(category) => Some(category),
        }
    }
}

/// What a source said, each part `None` when it could not be told, never a guess. It is what a
/// person bought, where and when, so `Debug` hides all of it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ReadParts {
    pub kind: Option<ReadKind>,
    pub amount: Option<Amount>,
    /// The source's own, which may not be the account's.
    pub currency: Option<Currency>,
    pub occurred_at: Option<OffsetDateTime>,
    pub merchant: Option<Merchant>,
}

impl fmt::Debug for ReadParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReadParts(******)")
    }
}

/// What a ready draft holds for its person to decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// The account the person picked before the reading, if they did.
    pub account: Option<AccountId>,
    pub parts: ReadParts,
    /// A transaction the person has already that may be this one, found on each reading and never
    /// stored: of the same amount and currency, within `DUPLICATE_WITHIN_DAYS`, in the draft's
    /// account or in any when it has none. The closest in time, then the lowest id.
    pub possible_duplicate: Option<Transaction>,
}

/// An open draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub id: DraftId,
    pub source: DraftSource,
    /// `None` when the source was unreadable.
    pub proposal: Option<Proposal>,
    /// When it was read.
    pub created_at: OffsetDateTime,
}

impl Draft {
    pub fn state(&self) -> DraftState {
        match self.proposal {
            Some(_) => DraftState::Ready,
            None => DraftState::Unreadable,
        }
    }
}

/// A source as it was read, to keep as a draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReading {
    /// The draft's, when the source makes a new one: read again, it keeps the one it had.
    pub id: DraftId,
    pub source: DraftSource,
    pub fingerprint: Fingerprint,
    /// The account the person picked. It is judged even when nothing was read, and kept only when
    /// something was.
    pub account: Option<AccountId>,
    /// `None` when the source was unreadable.
    pub parts: Option<ReadParts>,
}

/// The draft a source made before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EarlierReading {
    pub state: DraftState,
    /// Whether the transaction a confirmed one became is still there.
    pub is_recorded: bool,
}

/// What the store does with a source that is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadingStep {
    /// Make a draft: the source is new.
    Make,
    /// Keep what was read now on the draft the source made before.
    ReadAgain,
    /// Answer the draft as it is, which waits for its person already.
    Answer,
}

/// Decides what a source makes, by the draft it made `earlier`, so that one source is one draft
/// however many times it is sent.
pub fn decide(earlier: Option<EarlierReading>) -> Result<ReadingStep, CapitalError> {
    let Some(earlier) = earlier else {
        return Ok(ReadingStep::Make);
    };
    match earlier.state {
        DraftState::Ready => Ok(ReadingStep::Answer),
        DraftState::Confirmed if earlier.is_recorded => Err(CapitalError::ReceiptAlreadyRecorded),
        DraftState::Unreadable
        | DraftState::Confirmed
        | DraftState::Discarded
        | DraftState::Expired => Ok(ReadingStep::ReadAgain),
    }
}

/// The ready drafts read before this instant have waited too long, at `now`.
pub fn expired_before(now: OffsetDateTime) -> OffsetDateTime {
    now - WAITS_FOR
}

/// Where a draft stands among those of its person, by when it was read.
pub type DraftKey = RecordKey<DraftId>;

impl Keyed<DraftId> for Draft {
    fn key(&self) -> DraftKey {
        RecordKey::new(self.created_at, self.id)
    }
}

/// The page that `read` makes of a person's drafts, as `record_key::page_of` says.
pub fn page_of(read: Vec<Draft>, limit: PageLimit) -> Result<Page<Draft>, CapitalError> {
    record_key::page_of(read, limit)
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use barras_kernel::fixed_code::assert_catalog;
    use rust_decimal::Decimal;

    use super::*;
    use crate::domain::category::CategoryId;
    use crate::domain::category_choice::DefaultCategory;

    fn draft(proposal: Option<Proposal>) -> Draft {
        Draft {
            id: DraftId::generate(),
            source: DraftSource::Receipt,
            proposal,
            created_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn the_codes_of_the_sources_and_of_the_states_are_these() {
        assert_catalog::<DraftSource>(&["receipt", "statement", "wallet"], "photo");
        assert_catalog::<DraftState>(
            &["ready", "unreadable", "confirmed", "discarded", "expired"],
            "open",
        );
    }

    #[test]
    fn a_source_makes_one_draft_and_is_read_again_only_when_nothing_of_it_is_left() {
        let earlier = |state, is_recorded| Some(EarlierReading { state, is_recorded });
        for (before, step) in [
            (None, ReadingStep::Make),
            (earlier(DraftState::Ready, false), ReadingStep::Answer),
            (
                earlier(DraftState::Unreadable, false),
                ReadingStep::ReadAgain,
            ),
            (
                earlier(DraftState::Discarded, false),
                ReadingStep::ReadAgain,
            ),
            (earlier(DraftState::Expired, false), ReadingStep::ReadAgain),
            (
                earlier(DraftState::Confirmed, false),
                ReadingStep::ReadAgain,
            ),
        ] {
            assert_eq!(decide(before).unwrap(), step, "{before:?}");
        }
        let refused = decide(earlier(DraftState::Confirmed, true)).unwrap_err();
        assert_eq!(refused.code(), CapitalError::RECEIPT_ALREADY_RECORDED);
    }

    #[test]
    fn a_category_says_its_kind_and_a_kind_alone_says_no_category() {
        let kind = TransactionKind::Income;
        assert_eq!(ReadKind::Kind(kind).kind(), kind);
        assert_eq!(ReadKind::Kind(kind).category(), None);
        for category in [
            CategoryChoice::Default(DefaultCategory::read(kind, "salary").unwrap()),
            CategoryChoice::Own {
                id: CategoryId::generate(),
                kind,
            },
        ] {
            assert_eq!(ReadKind::Category(category).kind(), kind);
            assert_eq!(ReadKind::Category(category).category(), Some(category));
        }
    }

    #[test]
    fn a_draft_with_a_proposal_is_ready_and_one_without_unreadable() {
        let proposal = Proposal {
            account: None,
            parts: ReadParts::default(),
            possible_duplicate: None,
        };
        assert_eq!(draft(Some(proposal)).state(), DraftState::Ready);
        assert_eq!(draft(None).state(), DraftState::Unreadable);
    }

    #[test]
    fn a_draft_waits_30_days() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::days(30);
        assert_eq!(expired_before(now), OffsetDateTime::UNIX_EPOCH);
    }

    #[test]
    fn debug_shows_nothing_of_what_was_read() {
        let parts = ReadParts {
            kind: Some(ReadKind::Kind(TransactionKind::Expense)),
            amount: Some(Amount::new(Decimal::new(123_456, 2)).unwrap()),
            currency: Some(Currency::COP),
            occurred_at: Some(OffsetDateTime::UNIX_EPOCH),
            merchant: Some(Merchant::parse("Droguería").unwrap()),
        };
        let shown = format!(
            "{:?}",
            draft(Some(Proposal {
                account: None,
                parts,
                possible_duplicate: None,
            }))
        );
        assert!(shown.contains("ReadParts(******)"), "{shown}");
        for part in ["Droguería", "1234", "COP", "Expense", "occurred_at"] {
            assert!(!shown.contains(part), "{shown}");
        }
    }
}
