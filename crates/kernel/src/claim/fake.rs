//! `FakeClaims`: the claims of ids in memory, for the fakes of the modules' stores.

use std::sync::{Mutex, MutexGuard, PoisonError};

use time::OffsetDateTime;

use super::{Claim, ClaimError, ClaimId, Content, all_repeat, decide, spent_before};
use crate::{UserId, uuid_at};

/// A row of the table `record_claims`, which here holds what was sent rather than its digest.
#[derive(Debug)]
struct ClaimRow {
    id: ClaimId,
    user: UserId,
    claim: Claim<Content>,
    deleted_at: Option<OffsetDateTime>,
}

impl ClaimRow {
    fn deleted(user: UserId, id: ClaimId, at: OffsetDateTime) -> Self {
        Self {
            id,
            user,
            claim: Claim::Deleted,
            deleted_at: Some(at),
        }
    }
}

/// Everyone's claims, which the fakes of every store share, as the table `record_claims` is one.
#[derive(Debug, Default)]
pub struct FakeClaims(Mutex<Vec<ClaimRow>>);

impl FakeClaims {
    // A test that panics while it holds the lock leaves the rows as they were, which is all a fake
    // needs.
    fn rows(&self) -> MutexGuard<'_, Vec<ClaimRow>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a try under each id, with what it sent, is a repeat, or why it is refused. A first one
    /// writes no claim here: its store calls `keep` for each once nothing refused the record, as a
    /// step refused is dropped.
    pub fn are_repeats(
        &self,
        user: UserId,
        tries: &[(ClaimId, &Content)],
    ) -> Result<bool, ClaimError> {
        let mut tries = tries.to_vec();
        // The store claims in this order, and the first id refused is the one that answers.
        tries.sort_by_key(|(id, _)| id.as_uuid());
        let rows = self.rows();
        let one = |(id, sent): &(ClaimId, &Content)| {
            let Some(row) = rows.iter().find(|row| row.id == *id) else {
                return Ok(false);
            };
            let own = (row.user == user).then_some(&row.claim);
            decide(own, *sent).map(|()| true)
        };
        let repeats: Vec<bool> = tries.iter().map(one).collect::<Result<_, _>>()?;
        all_repeat(&repeats)
    }

    /// `are_repeats` of one id.
    pub fn is_repeat(&self, user: UserId, id: ClaimId, sent: &Content) -> Result<bool, ClaimError> {
        self.are_repeats(user, &[(id, sent)])
    }

    /// Claims `id` for the record made from what was `sent`.
    pub fn keep(&self, user: UserId, id: ClaimId, sent: Content) {
        self.rows().push(ClaimRow {
            id,
            user,
            claim: Claim::Kept(sent),
            deleted_at: None,
        });
    }

    /// Leaves the `id` of the person's record claimed by a deleted one. The claims that guard nothing
    /// any more stay here: `deleted` does not count them, and their ids are too old for a try.
    pub fn delete(&self, user: UserId, id: ClaimId, at: OffsetDateTime) {
        let mut rows = self.rows();
        rows.retain(|row| row.id != id);
        rows.push(ClaimRow::deleted(user, id, at));
    }

    /// Leaves the person `count` claims of deleted records, each of an id of its own.
    pub fn delete_more(&self, user: UserId, count: usize, at: OffsetDateTime) {
        let id = || ClaimId::from_uuid(uuid_at(at));
        let more = (0..count).map(|_| ClaimRow::deleted(user, id(), at));
        self.rows().extend(more);
    }

    /// How many of the person's records deleted by `now` still guard their ids.
    pub fn deleted(&self, user: UserId, now: OffsetDateTime) -> usize {
        let spent = spent_before(now);
        let rows = self.rows();
        let own = rows.iter().filter(|row| row.user == user);
        own.filter(|row| row.deleted_at.is_some_and(|gone| gone >= spent))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;
    use crate::claim::RecordKind;

    #[test]
    fn it_answers_several_ids_as_the_store_does() {
        let (claims, user) = (FakeClaims::default(), UserId::generate());
        let now = OffsetDateTime::UNIX_EPOCH + Duration::days(20_000);
        let ids = [0, 1, 2].map(|_| ClaimId::from_uuid(uuid_at(now)));
        let [one, two, fresh] = ids;
        let sent = Content::of(RecordKind::Transfer).field("note", "Cambio");
        let other = Content::of(RecordKind::Transfer);
        let both = [(two, &sent), (one, &sent)];
        assert_eq!(claims.are_repeats(user, &both), Ok(false));
        claims.keep(user, one, sent.clone());
        claims.keep(user, two, sent.clone());
        assert_eq!(claims.are_repeats(user, &both), Ok(true));
        for (whose, tries) in [
            (user, [(one, &sent), (fresh, &sent)]),
            (user, [(one, &sent), (two, &other)]),
            (UserId::generate(), both),
        ] {
            let answer = claims.are_repeats(whose, &tries);
            assert_eq!(answer, Err(ClaimError::Taken));
        }
        claims.delete(user, two, now);
        assert_eq!(claims.are_repeats(user, &both), Err(ClaimError::Deleted));
        assert_eq!(claims.deleted(user, now), 1);
        assert_eq!(claims.deleted(user, now + Duration::days(92)), 0);
    }

    #[test]
    fn a_deleted_record_guards_its_id_to_the_last_instant() {
        let claims = FakeClaims::default();
        let user = UserId::generate();
        let now = OffsetDateTime::UNIX_EPOCH + time::Duration::days(10_000);
        claims.delete_more(user, 2, spent_before(now));
        assert_eq!(claims.deleted(user, now), 2);
        assert_eq!(claims.deleted(user, now + time::Duration::SECOND), 0);
        assert_eq!(claims.deleted(UserId::generate(), now), 0);
    }
}
