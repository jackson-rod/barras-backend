//! `RecordKey`: the place of a dated record among its like, by its instant and then its id (BAR-24
//! plan S8).

use std::fmt::Display;

use thiserror::Error;
use time::OffsetDateTime;

use crate::record_date::is_in_range;
use crate::{Cursor, KernelError, Page, PageLimit};

/// The nanoseconds in a microsecond.
const NANOSECONDS: i128 = 1_000;

/// The id of a dated record, as its cursor writes it.
pub trait RecordId: Copy + Display {
    /// Reads the canonical form of the id, the one `Display` writes, and no other.
    fn read(text: &str) -> Option<Self>;
}

/// A record that has a place among its like, by its own instant.
pub trait Keyed<Id> {
    fn key(&self) -> RecordKey<Id>;
}

/// So that a record among borrowed ones has its place too.
impl<Id, T: Keyed<Id>> Keyed<Id> for &T {
    fn key(&self) -> RecordKey<Id> {
        (**self).key()
    }
}

/// Where a record stands among its like: in order of instant, and of id at one instant. It is the
/// order of an investment's replay and of the lists, whose cursors it is written into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RecordKey<Id> {
    // Declared first, since the derived order compares the fields as they stand.
    occurred_at: OffsetDateTime,
    id: Id,
}

/// The text is not a cursor that `RecordKey::encode` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a cursor is an instant in microseconds and an id")]
pub struct RecordKeyError;

impl<Id: RecordId> RecordKey<Id> {
    /// The instant is cut to the microsecond, which is what the cursor and Postgres keep.
    pub fn new(occurred_at: OffsetDateTime, id: Id) -> Self {
        Self {
            occurred_at: occurred_at.truncate_to_microsecond(),
            id,
        }
    }

    /// Where `record` stands.
    pub fn of(record: &impl Keyed<Id>) -> Self {
        record.key()
    }

    pub fn occurred_at(self) -> OffsetDateTime {
        self.occurred_at
    }

    pub fn id(self) -> Id {
        self.id
    }

    /// `<Unix microseconds in decimal>_<id>`, with a `-` before the number of a date before 1970.
    pub fn encode(self) -> Result<Cursor, KernelError> {
        let microseconds = self.occurred_at.unix_timestamp_nanos() / NANOSECONDS;
        Cursor::new(format!("{microseconds}_{}", self.id))
    }

    /// Reads what `encode` writes and refuses any other text. The record may be gone: its place is
    /// still one. An instant no record may have is refused, since a forged one could lie before what
    /// Postgres can hold.
    pub fn decode(text: &str) -> Result<Self, RecordKeyError> {
        let (microseconds, id) = text.split_once('_').ok_or(RecordKeyError)?;
        let microseconds: i64 = microseconds.parse().map_err(|_| RecordKeyError)?;
        let occurred_at =
            OffsetDateTime::from_unix_timestamp_nanos(i128::from(microseconds) * NANOSECONDS)
                .map_err(|_| RecordKeyError)?;
        let key = Self::new(occurred_at, Id::read(id).ok_or(RecordKeyError)?);
        // `parse` takes `+1`, `01` and `-0` too, which `encode` never writes.
        let is_ours = key.encode().is_ok_and(|cursor| cursor.as_str() == text);
        if is_ours && is_in_range(occurred_at) {
            Ok(key)
        } else {
            Err(RecordKeyError)
        }
    }
}

/// The page that `read` makes: the records from where the page starts, newest first, one more than
/// `limit` of them when another page follows.
pub fn page_of<T: Keyed<Id>, Id: RecordId>(
    mut read: Vec<T>,
    limit: PageLimit,
) -> Result<Page<T>, KernelError> {
    let limit = limit.get() as usize;
    let goes_on = read.len() > limit;
    read.truncate(limit);
    // A key always makes a cursor. Were one ever refused, the page must fail: without its cursor
    // it would pass for the last, and hide the records that follow.
    let next = read
        .last()
        .filter(|_| goes_on)
        .map(|last| last.key().encode())
        .transpose()?;
    Ok(Page { items: read, next })
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    /// Any id of the kernel's stands for that of a record.
    type NoteId = crate::InstrumentId;

    impl RecordId for NoteId {
        fn read(text: &str) -> Option<Self> {
            Self::parse(text).ok()
        }
    }

    type NoteKey = RecordKey<NoteId>;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Note(i64);

    impl Keyed<NoteId> for Note {
        fn key(&self) -> NoteKey {
            key(self.0, ID)
        }
    }

    #[test]
    fn a_page_names_the_next_only_when_one_more_was_read() {
        let limit = PageLimit::new(2).unwrap();
        let read = |count: i64| (0..count).map(Note).collect::<Vec<_>>();
        let whole = page_of(read(2), limit).unwrap();
        assert_eq!((whole.items, whole.next), (read(2), None));
        let first = page_of(read(3), limit).unwrap();
        assert_eq!(first.items, read(2));
        assert_eq!(first.next, Some(NoteKey::of(&Note(1)).encode().unwrap()));
    }

    const ID: &str = "01a28818-3aaf-72c3-88d2-bee735a927e3";
    const LATER_ID: &str = "01a28818-3aaf-72c3-88d2-bee735a927e4";

    fn key(microseconds: i64, id: &str) -> NoteKey {
        NoteKey::new(
            OffsetDateTime::UNIX_EPOCH + Duration::microseconds(microseconds),
            NoteId::parse(id).unwrap(),
        )
    }

    #[test]
    fn a_key_is_written_as_its_microseconds_and_its_id_and_read_back() {
        for microseconds in [0, 1, 1_797_681_600_123_456, -1, -2_208_970_800_000_000] {
            let key = key(microseconds, ID);
            let cursor = key.encode().unwrap();
            assert_eq!(cursor.as_str(), format!("{microseconds}_{ID}"));
            assert_eq!(NoteKey::decode(cursor.as_str()), Ok(key));
        }
    }

    #[test]
    fn a_key_holds_its_instant_cut_to_the_microsecond() {
        for (nanoseconds, microseconds) in [(1_999, 1), (-1, -1), (-1_000, -1)] {
            let at = OffsetDateTime::UNIX_EPOCH + Duration::nanoseconds(nanoseconds);
            let id = NoteId::parse(ID).unwrap();
            assert_eq!(NoteKey::new(at, id), key(microseconds, ID));
        }
        assert_eq!(
            key(7, ID).occurred_at(),
            OffsetDateTime::UNIX_EPOCH + Duration::microseconds(7)
        );
        assert_eq!(key(7, ID).id().to_string(), ID);
    }

    #[test]
    fn keys_stand_in_order_of_instant_and_then_of_id() {
        assert!(key(1, LATER_ID) < key(2, ID));
        assert!(key(1, ID) < key(1, LATER_ID));
        assert!(key(-1, LATER_ID) < key(0, ID));
    }

    #[test]
    fn any_other_text_is_refused() {
        let malformed = [
            String::new(),
            "_".to_owned(),
            ID.to_owned(),
            "0".to_owned(),
            "0_".to_owned(),
            format!("_{ID}"),
            format!("0-{ID}"),
            format!("0__{ID}"),
            format!("0_{ID}_"),
            format!("0_{ID}0"),
            format!("0_{}", ID.to_uppercase()),
            format!("0_{}", ID.replace('-', "")),
            format!(" 0_{ID}"),
            format!("+1_{ID}"),
            format!("-0_{ID}"),
            format!("01_{ID}"),
            format!("--1_{ID}"),
            format!("1.5_{ID}"),
            format!("0x1_{ID}"),
            // Past what 64 bits hold, and within them but past the years `time` holds.
            format!("9223372036854775808_{ID}"),
            format!("9223372036854775807_{ID}"),
        ];
        for text in malformed {
            assert_eq!(NoteKey::decode(&text), Err(RecordKeyError), "{text}");
        }
    }

    #[test]
    fn an_instant_before_1900_in_bogota_is_refused() {
        for microseconds in [-2_208_970_800_000_001_i64, -300_000_000_000_000_000] {
            let text = format!("{microseconds}_{ID}");
            assert_eq!(NoteKey::decode(&text), Err(RecordKeyError), "{text}");
        }
    }
}
