//! `Content`: what the app sent to make a record, as the one text a repeat is told by (ADR-0056;
//! BAR-116 plan R4).

use std::fmt::{self, Display, Write};

use time::OffsetDateTime;

use super::RecordKind;
use crate::fixed_code::FixedCode;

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
    pub fn kind(&self) -> RecordKind {
        self.kind
    }

    /// The text, for the store to digest and for nothing else.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The content of a record of `kind`, before its fields: each module writes those of its own
    /// records, with a test that pins the text.
    pub fn of(kind: RecordKind) -> Self {
        let text = String::new();
        Self { kind, text }.field("record", kind.code())
    }

    /// The line of a field that was sent.
    pub fn field(mut self, name: &str, value: impl Display) -> Self {
        let value = value.to_string();
        // Writing to a `String` never fails.
        let _ = writeln!(self.text, "{name}:{}={value}", value.len());
        self
    }

    /// The line of a field that may be left out, which then has none.
    pub fn optional(self, name: &str, value: Option<impl Display>) -> Self {
        match value {
            Some(value) => self.field(name, value),
            None => self,
        }
    }
}

/// An instant as its microseconds since 1970, whatever the offset it was sent with. It is not
/// written as a date: `to_offset` panics on the last hours of the calendar, which an app may send.
pub fn instant(at: OffsetDateTime) -> i128 {
    at.truncate_to_microsecond().unix_timestamp_nanos() / 1_000
}

#[cfg(test)]
mod tests {
    use time::UtcOffset;

    use super::*;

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
        let content = Content::of(RecordKind::Transaction).field("note", "Almuerzo");
        assert_eq!(format!("{content:?}"), "Content(Transaction, ******)");
    }
}
