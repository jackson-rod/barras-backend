//! The claim of an id: how a record is made once under the id the app gives it, however many times
//! its request arrives (BAR-43 spec §3.16; ADR-0056).

mod content;
#[cfg(any(test, feature = "testing"))]
mod fake;

use thiserror::Error;
use time::{Duration, OffsetDateTime};

use crate::define_id;
use crate::fixed_code::FixedCode;

pub use content::{Content, instant};
#[cfg(any(test, feature = "testing"))]
pub use fake::FakeClaims;

define_id!(
    /// The id of a record, whatever its kind, as its claim holds it: no two claims share one, of
    /// one kind or of two, of one person or of two.
    ClaimId
);

/// Why the id of a record is refused. Each module answers it with codes of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ClaimError {
    /// It is no UUID version 7, or was made too long ago or too far ahead to be a new one.
    #[error("a new record's id is a UUID version 7 of the last 90 days")]
    IdNotValid,
    /// It holds other content of the person's, or is another person's: one answer for both, which
    /// never tells whose it is.
    #[error("the id is of another record")]
    Taken,
    /// The person deleted the record that was made under it.
    #[error("the record of that id was deleted")]
    Deleted,
}

/// How old an id may be, by the time it carries, when nothing has claimed it: how long the app may
/// keep a record made without signal.
const GOOD_FOR: Duration = Duration::days(90);

/// How far ahead of the server's clock an id may be made: a phone's clock may be wrong by hours.
const MADE_AHEAD: Duration = Duration::days(1);

/// The most records a person deletes in the days the claim of a deleted one guards its id
/// (`spent_before`) before they make no other. Records made and deleted in a loop pass no
/// limit on what a person keeps, and each leaves a claim, which every deletion of theirs and that of the person
/// go through. A deletion is never refused, so the claims a person holds are at most these and those
/// of all they keep.
pub const DELETED_LIMIT: usize = 100_000;

/// The records an app gives an id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordKind {
    Transaction,
    Transfer,
    Movement,
    Account,
    Investment,
    Goal,
    /// An add or a take-back. A move is two of them, each claimed under its own id.
    Contribution,
    /// A list of instruments.
    Watchlist,
    PriceAlert,
}

impl FixedCode for RecordKind {
    const ALL: &'static [Self] = &[
        Self::Transaction,
        Self::Transfer,
        Self::Movement,
        Self::Account,
        Self::Investment,
        Self::Goal,
        Self::Contribution,
        Self::Watchlist,
        Self::PriceAlert,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Transaction => "transaction",
            Self::Transfer => "transfer",
            Self::Movement => "movement",
            Self::Account => "account",
            Self::Investment => "investment",
            Self::Goal => "goal",
            Self::Contribution => "contribution",
            Self::Watchlist => "watchlist",
            Self::PriceAlert => "price_alert",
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
    pub fn may_be_new(self, now: OffsetDateTime) -> Result<(), ClaimError> {
        let made_at = self.made_at().ok_or(ClaimError::IdNotValid)?;
        // Subtracted, never added to the clock: a difference of two instants cannot overflow.
        let age = now - made_at;
        if age > GOOD_FOR || age < -MADE_AHEAD {
            return Err(ClaimError::IdNotValid);
        }
        Ok(())
    }
}

/// The claims of records deleted before this instant guard nothing any more, at `now`: the id of
/// each was made a day after its claim at most, so it is too old by now to be claimed again.
pub fn spent_before(now: OffsetDateTime) -> OffsetDateTime {
    now - (GOOD_FOR + MADE_AHEAD)
}

/// One try at making a record under the id the app gave it, `E` being the error of its module.
#[derive(Debug)]
pub struct Attempt<I, T, E> {
    pub id: I,
    /// What the app sent, before anything judged or changed it: what a repeat is told by.
    pub sent: Content,
    /// The record to make, or why the use case refuses to make it. The store reads it only when
    /// this try is the first of its id: a repeat makes nothing, so nothing refuses it.
    pub judged: Result<T, E>,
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
pub fn decide<D: PartialEq>(found: Option<&Claim<D>>, sent: &D) -> Result<(), ClaimError> {
    match found {
        Some(Claim::Deleted) => Err(ClaimError::Deleted),
        Some(Claim::Kept(kept)) if kept == sent => Ok(()),
        Some(Claim::Kept(_)) | None => Err(ClaimError::Taken),
    }
}

/// Whether a step that makes several records at once, each under an id of its own, is a repeat,
/// from whether each id is one. The step made them all or none, so a mix of the two is no try of
/// it that came before: it answers as other content does.
pub fn all_repeat(repeats: &[bool]) -> Result<bool, ClaimError> {
    match (repeats.contains(&true), repeats.contains(&false)) {
        (true, true) => Err(ClaimError::Taken),
        (repeats, _) => Ok(repeats),
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::fixed_code::assert_catalog;
    use crate::uuid_at;

    const NOW: OffsetDateTime = datetime!(2026-12-24 12:00 UTC);

    #[test]
    fn its_codes_are_these_in_this_order() {
        let codes = [
            "transaction",
            "transfer",
            "movement",
            "account",
            "investment",
            "goal",
            "contribution",
            "watchlist",
            "price_alert",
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
            assert_eq!(other.may_be_new(NOW), Err(ClaimError::IdNotValid));
        }
    }

    #[test]
    fn an_id_is_good_for_90_days_and_from_a_day_ahead() {
        let millisecond = Duration::milliseconds(1);
        for (made_at, answer) in [
            (NOW, Ok(())),
            (NOW - GOOD_FOR, Ok(())),
            (NOW - GOOD_FOR - millisecond, Err(ClaimError::IdNotValid)),
            (NOW + MADE_AHEAD, Ok(())),
            (NOW + MADE_AHEAD + millisecond, Err(ClaimError::IdNotValid)),
        ] {
            let id = ClaimId::from_uuid(uuid_at(made_at));
            assert_eq!(id.may_be_new(NOW), answer, "{made_at}");
        }
    }

    #[test]
    fn the_claim_of_a_deleted_record_outlives_the_last_day_its_id_is_good() {
        // Made as far ahead as an id may be, then claimed and deleted at once.
        let id = ClaimId::from_uuid(uuid_at(NOW + MADE_AHEAD));
        let last = NOW + Duration::days(91);
        assert_eq!(id.may_be_new(last), Ok(()));
        assert_eq!(spent_before(last), NOW);
    }

    #[test]
    fn the_same_content_is_a_repeat_and_any_other_or_no_claim_is_taken() {
        let kept = Claim::Kept("lunch");
        assert_eq!(decide(Some(&kept), &"lunch"), Ok(()));
        assert_eq!(decide(Some(&kept), &"dinner"), Err(ClaimError::Taken));
        assert_eq!(decide(None, &"lunch"), Err(ClaimError::Taken));
    }

    #[test]
    fn a_deleted_record_s_id_is_deleted_whatever_the_content() {
        let answer = decide(Some(&Claim::Deleted), &"lunch");
        assert_eq!(answer, Err(ClaimError::Deleted));
    }

    #[test]
    fn a_first_and_a_repeat_give_their_record() {
        for made in [Made::First(1), Made::Repeat(1)] {
            assert_eq!(made.into_record(), 1);
        }
    }

    #[test]
    fn several_ids_are_a_repeat_when_each_is_and_a_mix_is_taken() {
        for (repeats, answer) in [
            (vec![false], Ok(false)),
            (vec![true], Ok(true)),
            (vec![false, false], Ok(false)),
            (vec![true, true], Ok(true)),
            (vec![true, false], Err(ClaimError::Taken)),
            (vec![false, true], Err(ClaimError::Taken)),
        ] {
            assert_eq!(all_repeat(&repeats), answer, "{repeats:?}");
        }
    }
}
