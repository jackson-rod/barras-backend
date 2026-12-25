//! The claim of an id: how a record is made once under the id the app gives it, however many times
//! its request arrives (BAR-43 spec §3.16; ADR-0056).

use barras_kernel::define_id;
use barras_kernel::fixed_code::FixedCode;
use time::{Duration, OffsetDateTime};

use crate::domain::content::Content;
use crate::domain::errors::CapitalError;

define_id!(
    /// The id of a record, whatever its kind, as its claim holds it: no two claims share one, of
    /// one kind or of two, of one person or of two.
    ClaimId
);

/// How old an id may be, by the time it carries, when nothing has claimed it: how long the app may
/// keep a record made without signal.
const GOOD_FOR: Duration = Duration::days(90);

/// How far ahead of the server's clock an id may be made: a phone's clock may be wrong by hours.
const MADE_AHEAD: Duration = Duration::days(1);

/// The records an app gives an id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordKind {
    Transaction,
    Transfer,
    Movement,
    Account,
    Investment,
}

impl FixedCode for RecordKind {
    const ALL: &'static [Self] = &[
        Self::Transaction,
        Self::Transfer,
        Self::Movement,
        Self::Account,
        Self::Investment,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Transaction => "transaction",
            Self::Transfer => "transfer",
            Self::Movement => "movement",
            Self::Account => "account",
            Self::Investment => "investment",
        }
    }
}

impl ClaimId {
    /// When the id says it was made: `None` for one that is no UUID version 7.
    pub fn made_at(self) -> Option<OffsetDateTime> {
        let id = self.as_uuid();
        if id.get_version_num() != 7 {
            return None;
        }
        // Its first 48 bits are the milliseconds since 1970.
        let milliseconds = i128::try_from(id.as_u128() >> 80).ok()?;
        OffsetDateTime::from_unix_timestamp_nanos(milliseconds * 1_000_000).ok()
    }

    /// Refuses an id made too long before `now`, or too far after it, to be claimed for the first
    /// time. One claimed already is not judged by its age: a late repeat still answers.
    pub fn may_be_new(self, now: OffsetDateTime) -> Result<(), CapitalError> {
        let made_at = self.made_at().ok_or(CapitalError::RecordIdNotValid)?;
        // Subtracted, never added to the clock: a difference of two instants cannot overflow.
        let age = now - made_at;
        if age > GOOD_FOR || age < -MADE_AHEAD {
            return Err(CapitalError::RecordIdNotValid);
        }
        Ok(())
    }
}

/// The claims of records deleted before this instant guard nothing any more, at `now`: the id of
/// each was made a day after its claim at most, so it is too old by now to be claimed again.
pub fn spent_before(now: OffsetDateTime) -> OffsetDateTime {
    now - (GOOD_FOR + MADE_AHEAD)
}

/// One try at making a record under the id the app gave it.
#[derive(Debug)]
pub struct Attempt<I, T> {
    pub id: I,
    /// What the app sent, before anything judged or changed it: what a repeat is told by.
    pub sent: Content,
    /// The record to make, or why the use case refuses to make it. The store reads it only when
    /// this try is the first of its id: a repeat makes nothing, so nothing refuses it.
    pub judged: Result<T, CapitalError>,
}

/// A record that a try made, or that an earlier one had made already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Made<T> {
    First(T),
    /// The record as it is now, which may not be as it was sent: the try changed nothing.
    Repeat(T),
}

impl<T> Made<T> {
    /// The record, whichever try made it.
    pub fn into_record(self) -> T {
        match self {
            Self::First(record) | Self::Repeat(record) => record,
        }
    }
}

/// What the claim of an id holds, `D` standing for what was sent: its digest in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claim<D> {
    Kept(D),
    /// The person deleted the record, and nothing of what was sent is left.
    Deleted,
}

/// Decides on a try whose id is claimed already: `found` is the claim among the person's own, and
/// `sent` what this try sent. `Ok` is a repeat, to answer with the record. No claim of theirs means
/// it is another person's, which answers as other content does, so that nothing tells whose it is.
pub fn decide<D: PartialEq>(found: Option<&Claim<D>>, sent: &D) -> Result<(), CapitalError> {
    match found {
        Some(Claim::Deleted) => Err(CapitalError::RecordDeleted),
        Some(Claim::Kept(kept)) if kept == sent => Ok(()),
        Some(Claim::Kept(_)) | None => Err(CapitalError::RecordIdTaken),
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;
    use barras_kernel::{AppError, uuid_at};
    use time::macros::datetime;

    use super::*;

    const NOW: OffsetDateTime = datetime!(2026-12-24 12:00 UTC);

    fn code(answer: Result<(), CapitalError>) -> Option<&'static str> {
        answer.err().map(|error| error.code())
    }

    #[test]
    fn its_codes_are_these_in_this_order() {
        let codes = [
            "transaction",
            "transfer",
            "movement",
            "account",
            "investment",
        ];
        assert_catalog::<RecordKind>(&codes, "budget");
    }

    #[test]
    fn an_id_says_when_it_was_made_unless_it_is_of_another_version() {
        let made = ClaimId::from_uuid(uuid_at(NOW + Duration::milliseconds(7)));
        assert_eq!(made.made_at(), Some(NOW + Duration::milliseconds(7)));
        for other in [
            "f47ac10b-58cc-4372-a567-0e02b2c3d479",
            "00000000-0000-0000-0000-000000000000",
            // Version 7, of a time past the calendar's end.
            "ffffffff-ffff-7fff-bfff-ffffffffffff",
        ] {
            let other = ClaimId::parse(other).unwrap();
            assert_eq!(other.made_at(), None);
            assert_eq!(code(other.may_be_new(NOW)), Some("VALIDATION_FAILED"));
        }
    }

    #[test]
    fn an_id_is_good_for_90_days_and_from_a_day_ahead() {
        let millisecond = Duration::milliseconds(1);
        for (made_at, refused) in [
            (NOW, None),
            (NOW - GOOD_FOR, None),
            (NOW - GOOD_FOR - millisecond, Some("VALIDATION_FAILED")),
            (NOW + MADE_AHEAD, None),
            (NOW + MADE_AHEAD + millisecond, Some("VALIDATION_FAILED")),
        ] {
            let id = ClaimId::from_uuid(uuid_at(made_at));
            assert_eq!(code(id.may_be_new(NOW)), refused, "{made_at}");
        }
    }

    #[test]
    fn the_claim_of_a_deleted_record_outlives_the_last_day_its_id_is_good() {
        // Made as far ahead as an id may be, then claimed and deleted at once.
        let id = ClaimId::from_uuid(uuid_at(NOW + MADE_AHEAD));
        let last = NOW + Duration::days(91);
        assert_eq!(code(id.may_be_new(last)), None);
        assert_eq!(spent_before(last), NOW);
    }

    #[test]
    fn the_same_content_is_a_repeat_and_any_other_or_no_claim_is_taken() {
        let kept = Claim::Kept("lunch");
        assert_eq!(code(decide(Some(&kept), &"lunch")), None);
        assert_eq!(
            code(decide(Some(&kept), &"dinner")),
            Some("RECORD_ID_TAKEN")
        );
        assert_eq!(code(decide(None, &"lunch")), Some("RECORD_ID_TAKEN"));
    }

    #[test]
    fn a_deleted_record_s_id_is_deleted_whatever_the_content() {
        let answer = decide(Some(&Claim::Deleted), &"lunch");
        assert_eq!(code(answer), Some("RECORD_DELETED"));
    }

    #[test]
    fn a_first_and_a_repeat_give_their_record() {
        for made in [Made::First(1), Made::Repeat(1)] {
            assert_eq!(made.into_record(), 1);
        }
    }
}
