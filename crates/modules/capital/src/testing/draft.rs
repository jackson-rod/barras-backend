//! The fakes of `DraftStore` and of `Fingerprints`.

use std::cmp::Reverse;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::{Page, PageLimit, UserId};
use time::{Duration, OffsetDateTime};

use super::{FakeAccountStore, FakeCategoryStore, FakeTransactionStore, Outage, lock};
use crate::domain::account::AccountId;
use crate::domain::claim::{Attempt, Made};
use crate::domain::draft::{
    self, DUPLICATE_AMONG, DUPLICATE_WITHIN_DAYS, Draft, DraftId, DraftKey, DraftSource,
    DraftState, EarlierReading, NewReading, Proposal, ReadKind, ReadParts, ReadingStep,
};
use crate::domain::errors::CapitalError;
use crate::domain::fingerprint::Fingerprint;
use crate::domain::limits;
use crate::domain::transaction::{NewTransaction, Transaction, TransactionDetails, TransactionId};
use crate::ports::{DraftStore, Fingerprints, TransactionRecorded};

/// How many drafts the fake expires at once: few, so that a test sees more than one batch.
const EXPIRED_AT_ONCE: usize = 2;

/// A row of the table `transaction_drafts`.
#[derive(Debug)]
struct DraftRow {
    id: DraftId,
    user: UserId,
    source: DraftSource,
    state: DraftState,
    fingerprint: Fingerprint,
    /// What a ready one holds: the account picked, and what was read.
    held: Option<(Option<AccountId>, ReadParts)>,
    transaction: Option<TransactionId>,
    created_at: OffsetDateTime,
}

impl DraftRow {
    fn is_open_of(&self, user: UserId) -> bool {
        self.user == user && matches!(self.state, DraftState::Ready | DraftState::Unreadable)
    }

    fn close(&mut self, state: DraftState, transaction: Option<TransactionId>) {
        self.state = state;
        self.held = None;
        self.transaction = transaction;
    }
}

/// Everyone's drafts, over the accounts, the categories and the transactions other fakes hold.
#[derive(Debug, Default)]
pub struct FakeDraftStore {
    accounts: Arc<FakeAccountStore>,
    categories: Arc<FakeCategoryStore>,
    transactions: Arc<FakeTransactionStore>,
    rows: Mutex<Vec<DraftRow>>,
    pub outage: Outage,
}

/// The person's open draft of that id.
fn open_draft(
    rows: &mut [DraftRow],
    user: UserId,
    id: DraftId,
) -> Result<&mut DraftRow, CapitalError> {
    rows.iter_mut()
        .find(|row| row.is_open_of(user) && row.id == id)
        .ok_or(CapitalError::DraftNotFound)
}

/// Whether a transaction may be what was read: how far in time it is from it, if so.
fn distance(
    account: Option<AccountId>,
    parts: &ReadParts,
    recorded: &Transaction,
) -> Option<Duration> {
    let details = &recorded.details;
    let apart = (details.occurred_at - parts.occurred_at?).abs();
    let is_alike = parts.amount == Some(details.amount)
        && parts.currency == Some(recorded.currency)
        && account.is_none_or(|account| account == details.account);
    is_alike.then_some(apart)
}

impl FakeDraftStore {
    pub fn over(
        accounts: Arc<FakeAccountStore>,
        categories: Arc<FakeCategoryStore>,
        transactions: Arc<FakeTransactionStore>,
    ) -> Self {
        Self {
            accounts,
            categories,
            transactions,
            ..Self::default()
        }
    }

    /// Gives the person `count` more discarded drafts, of sources no test sends.
    pub fn discard_more(&self, user: UserId, count: usize, at: OffsetDateTime) {
        let more = (0..count).map(|_| DraftRow {
            id: DraftId::generate(),
            user,
            source: DraftSource::Receipt,
            state: DraftState::Discarded,
            fingerprint: Fingerprint::from_bytes([0xFF; 32]),
            held: None,
            transaction: None,
            created_at: at,
        });
        lock(&self.rows).extend(more);
    }

    /// Whether the transaction a draft became is still there: the table's key turns null when it is
    /// deleted.
    fn is_recorded(&self, row: &DraftRow) -> bool {
        let recorded = self.transactions.all_of(row.user);
        recorded.iter().any(|one| Some(one.id) == row.transaction)
    }

    fn answer(&self, row: &DraftRow) -> Draft {
        let proposal = row.held.as_ref().map(|(account, parts)| {
            let within = Duration::days(i64::from(DUPLICATE_WITHIN_DAYS));
            let mut recorded = self.transactions.all_of(row.user);
            recorded.retain(|one| {
                let at = one.details.occurred_at;
                parts
                    .occurred_at
                    .is_some_and(|read| (at - read).abs() <= within)
            });
            recorded.sort_by_key(|one| Reverse((one.details.occurred_at, one.id)));
            let alike = recorded
                .into_iter()
                .take(DUPLICATE_AMONG.into())
                .filter_map(|recorded| Some((distance(*account, parts, &recorded)?, recorded)));
            let closest = alike.min_by_key(|(apart, recorded)| (*apart, recorded.id));
            Proposal {
                account: *account,
                parts: parts.clone(),
                possible_duplicate: closest.map(|(_, recorded)| recorded),
            }
        });
        Draft {
            id: row.id,
            source: row.source,
            proposal,
            created_at: row.created_at,
        }
    }

    /// Refuses an account or an own category a draft may not name.
    fn check(&self, user: UserId, reading: &NewReading) -> Result<(), CapitalError> {
        if let Some(account) = reading.account
            && !self.accounts.is_active(user, account)
        {
            return Err(CapitalError::AccountNotFound);
        }
        let kind = reading.parts.as_ref().and_then(|parts| parts.kind);
        match kind.and_then(ReadKind::category) {
            Some(category) => self.categories.check(user, category),
            None => Ok(()),
        }
    }
}

#[async_trait]
impl DraftStore for FakeDraftStore {
    async fn keep(
        &self,
        user: UserId,
        reading: NewReading,
        at: OffsetDateTime,
    ) -> Result<Made<Draft>, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let own = || rows.iter().filter(|row| row.user == user);
        let ready = own().filter(|row| row.state == DraftState::Ready).count();
        let all = own().count();
        let earlier = rows
            .iter()
            .position(|row| row.user == user && row.fingerprint == reading.fingerprint);
        let step = draft::decide(earlier.map(|index| EarlierReading {
            state: rows[index].state,
            is_recorded: self.is_recorded(&rows[index]),
        }))?;
        if step == ReadingStep::Answer
            && let Some(index) = earlier
        {
            return Ok(Made::Repeat(self.answer(&rows[index])));
        }
        if step == ReadingStep::Make {
            limits::may_draft(ready, all)?;
        }
        self.check(user, &reading)?;
        let row = DraftRow {
            id: earlier.map_or(reading.id, |index| rows[index].id),
            user,
            source: reading.source,
            state: match reading.parts {
                Some(_) => DraftState::Ready,
                None => DraftState::Unreadable,
            },
            fingerprint: reading.fingerprint,
            held: reading.parts.map(|parts| (reading.account, parts)),
            transaction: None,
            created_at: at,
        };
        let draft = self.answer(&row);
        match earlier {
            Some(index) => rows[index] = row,
            None => rows.push(row),
        }
        Ok(Made::First(draft))
    }

    async fn list(
        &self,
        user: UserId,
        limit: PageLimit,
        after: Option<DraftKey>,
    ) -> Result<Page<Draft>, CapitalError> {
        self.outage.check()?;
        let mut drafts: Vec<Draft> = lock(&self.rows)
            .iter()
            .filter(|row| row.user == user && row.state == DraftState::Ready)
            .map(|row| self.answer(row))
            .filter(|draft| after.is_none_or(|after| DraftKey::of(draft) < after))
            .collect();
        drafts.sort_by_key(|draft| Reverse(DraftKey::of(draft)));
        draft::page_of(drafts, limit)
    }

    async fn find(&self, user: UserId, id: DraftId) -> Result<Draft, CapitalError> {
        self.outage.check()?;
        open_draft(&mut lock(&self.rows), user, id).map(|row| self.answer(row))
    }

    async fn confirm(
        &self,
        user: UserId,
        id: DraftId,
        attempt: Attempt<TransactionId, TransactionDetails>,
        at: OffsetDateTime,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let attempt = Attempt {
            id: attempt.id,
            sent: attempt.sent,
            judged: attempt.judged.map(NewTransaction::from),
        };
        let made = self.transactions.record_if(user, attempt, at, || {
            open_draft(&mut rows, user, id).map(drop)
        })?;
        if let Made::First(recorded) = &made {
            let row = open_draft(&mut rows, user, id)?;
            row.close(DraftState::Confirmed, Some(recorded.transaction.id));
        }
        Ok(made)
    }

    async fn discard(
        &self,
        user: UserId,
        id: DraftId,
        _at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        self.outage.check()?;
        open_draft(&mut lock(&self.rows), user, id)?.close(DraftState::Discarded, None);
        Ok(())
    }

    async fn expire(
        &self,
        before: OffsetDateTime,
        _at: OffsetDateTime,
    ) -> Result<u64, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let waited = rows
            .iter_mut()
            .filter(|row| row.state == DraftState::Ready && row.created_at < before);
        let mut expired = 0;
        for row in waited.take(EXPIRED_AT_ONCE) {
            row.close(DraftState::Expired, None);
            expired += 1;
        }
        Ok(expired)
    }
}

/// A source as `Fingerprints` takes it.
type Source = (UserId, DraftSource, Vec<String>);

/// Fingerprints that number the sources in the order they come, with no digest: each source has its
/// own, the same each time.
#[derive(Default)]
pub struct FakeFingerprints(Mutex<Vec<Source>>);

impl Fingerprints for FakeFingerprints {
    fn of(&self, user: UserId, source: DraftSource, text: &[String]) -> Fingerprint {
        let mut seen = lock(&self.0);
        let sought = (user, source, text.to_vec());
        let number = seen.iter().position(|one| *one == sought);
        let number = number.unwrap_or_else(|| {
            seen.push(sought);
            seen.len() - 1
        });
        let mut bytes = [0; 32];
        bytes[..8].copy_from_slice(&(number as u64).to_be_bytes());
        Fingerprint::from_bytes(bytes)
    }
}
