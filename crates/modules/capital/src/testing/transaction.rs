//! The fakes of `TransactionStore`, which is one of `CashFlowStore` too, and of `PersonZone`.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::{BOGOTA, Month, Page, PageLimit, TimeZone, UserId, bogota_date};
use time::{Date, OffsetDateTime, PrimitiveDateTime, UtcOffset};

use super::{
    AccountRow, FakeAccountStore, FakeCategoryStore, Outage, account_as_it_is, active_of, keep,
    lock,
};
use crate::domain::account::Account;
use crate::domain::activity::{ACTIVITY_LIMIT, TransactionActivity};
use crate::domain::cash_flow::{CategorySum, DaysInZone};
use crate::domain::category_choice::CategoryFilter;
use crate::domain::claim::{Attempt, ClaimId, Made};
use crate::domain::errors::CapitalError;
use crate::domain::figure::Figure;
use crate::domain::ledger::{self, LedgerWrite, Posted};
use crate::domain::limits;
use crate::domain::repetition::{Repetition, RepetitionId};
use crate::domain::transaction::{
    self, MonthInZone, NewTransaction, Transaction, TransactionDetails, TransactionFilter,
    TransactionId, TransactionKey,
};
use crate::ports::{CashFlowStore, PersonZone, TransactionRecorded, TransactionStore};

/// Every person's transactions, over the accounts and the categories the other two fakes hold, and
/// what repeats of them, here since recording starts one: `FakeRepetitionStore` does the rest.
#[derive(Debug, Default)]
pub struct FakeTransactionStore {
    pub(super) accounts: Arc<FakeAccountStore>,
    pub(super) categories: Arc<FakeCategoryStore>,
    pub(super) zones: Arc<FakePersonZone>,
    rows: Mutex<Vec<(UserId, Transaction)>>,
    /// Each with the state it was written with, which a reading replaces by its account's.
    pub(super) repetitions: Mutex<Vec<(UserId, Repetition)>>,
    pub outage: Outage,
}

/// How a transaction comes to be recorded.
pub(super) enum Recording {
    /// By its person, who starts a repetition with it or not.
    ByHand {
        starts: Option<RepetitionId>,
    },
    Repeated,
}

/// Where the person's transaction stands among the rows.
fn position(
    rows: &[(UserId, Transaction)],
    user: UserId,
    id: TransactionId,
) -> Result<usize, CapitalError> {
    rows.iter()
        .position(|(owner, kept)| *owner == user && kept.id == id)
        .ok_or(CapitalError::TransactionNotFound)
}

/// Decides `write` on the person's active accounts.
fn decide(
    accounts: &[AccountRow],
    user: UserId,
    write: LedgerWrite<'_>,
    at: OffsetDateTime,
) -> Result<Posted, CapitalError> {
    ledger::decide(write, &active_of(accounts, user), at)
}

/// The accounts a write of a transaction changed.
fn changed(posted: &Posted) -> impl Iterator<Item = &Account> {
    std::iter::once(&posted.account).chain(&posted.left)
}

impl FakeTransactionStore {
    pub fn over(
        accounts: Arc<FakeAccountStore>,
        categories: Arc<FakeCategoryStore>,
        zones: Arc<FakePersonZone>,
    ) -> Self {
        Self {
            accounts,
            categories,
            zones,
            ..Self::default()
        }
    }

    /// Gives the person `count` more transactions like `made`, whose id they share.
    pub fn repeat(&self, user: UserId, made: &Transaction, count: usize) {
        let more = std::iter::repeat_n((user, made.clone()), count);
        lock(&self.rows).extend(more);
    }

    /// The person's newest transactions, as Home reads them, each with its account's name, archived
    /// or not.
    pub(super) fn latest(&self, user: UserId) -> Vec<TransactionActivity> {
        let rows = lock(&self.rows);
        let accounts = lock(&self.accounts.rows);
        let own = rows.iter().filter(|(owner, _)| *owner == user);
        let mut latest: Vec<&Transaction> = own.map(|(_, kept)| kept).collect();
        latest.sort_by_key(|kept| Reverse(TransactionKey::of(kept)));
        let latest = latest.into_iter().take(ACTIVITY_LIMIT);
        latest
            .filter_map(|kept| {
                let details = &kept.details;
                let row = account_as_it_is(&accounts, user, details.account).ok()?;
                Some(TransactionActivity {
                    id: kept.id,
                    account: details.account,
                    account_name: row.account.name.clone(),
                    category: details.category,
                    amount: details.amount,
                    currency: kept.currency,
                    occurred_at: details.occurred_at,
                })
            })
            .collect()
    }

    /// Every transaction of the person's.
    pub(super) fn all_of(&self, user: UserId) -> Vec<Transaction> {
        let rows = lock(&self.rows);
        let own = rows.iter().filter(|(owner, _)| *owner == user);
        own.map(|(_, kept)| kept.clone()).collect()
    }

    /// Records the transaction of a try, unless `allowed` refuses a first one, which it is asked
    /// after `judged` and before anything else.
    pub(super) fn record_if(
        &self,
        user: UserId,
        attempt: Attempt<TransactionId, NewTransaction>,
        at: OffsetDateTime,
        allowed: impl FnOnce() -> Result<(), CapitalError>,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        let mut rows = lock(&self.rows);
        let id = attempt.id;
        let claim = ClaimId::from_uuid(id.as_uuid());
        let claims = &self.accounts.claims;
        if claims.is_repeat(user, claim, &attempt.sent)? {
            return self.as_it_is(&rows, user, id).map(Made::Repeat);
        }
        let new = attempt.judged?;
        allowed()?;
        let starts = new.repetition;
        let recording = Recording::ByHand { starts };
        let recorded = self.add(&mut rows, user, id, new.details, recording, at)?;
        claims.keep(user, claim, attempt.sent);
        Ok(Made::First(recorded))
    }

    /// Records one month of a repetition, with no claim.
    pub(super) fn repeat_as(
        &self,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
        at: OffsetDateTime,
    ) -> Result<TransactionRecorded, CapitalError> {
        let mut rows = lock(&self.rows);
        self.add(&mut rows, user, id, details, Recording::Repeated, at)
    }

    /// The step every transaction goes through, and the repetition it starts with it.
    fn add(
        &self,
        rows: &mut Vec<(UserId, Transaction)>,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
        recording: Recording,
        at: OffsetDateTime,
    ) -> Result<TransactionRecorded, CapitalError> {
        let kept = rows.iter().filter(|(owner, _)| *owner == user).count();
        limits::may_record_transaction(kept, self.accounts.claims.deleted(user, at))?;
        let mut accounts = lock(&self.accounts.rows);
        let posted = decide(&accounts, user, LedgerWrite::Record(&details), at);
        let is_repeated = matches!(recording, Recording::Repeated);
        // As the store has it: an account that is missing, then a category, then the balance. What
        // repeats keeps a category archived since.
        if !is_repeated && !matches!(posted, Err(CapitalError::AccountNotFound)) {
            self.categories.check(user, details.category)?;
        }
        let posted = posted?;
        // One that `repeat` gave the person holds its id with no claim.
        if rows.iter().any(|(_, kept)| kept.id == id) {
            return Err(CapitalError::RecordIdTaken);
        }
        let currency = posted.account.currency;
        if let Recording::ByHand { starts: Some(id) } = recording {
            let zone = self.zones.zone_of(user);
            let days = [details.occurred_at, at].map(|at| day_in(&zone, at));
            let started = Repetition::started(id, &details, currency, days[0], days[1]);
            let mut repetitions = lock(&self.repetitions);
            let kept = repetitions.iter().filter(|(owner, _)| *owner == user);
            limits::may_add_repetition(kept.count())?;
            repetitions.push((user, started));
        }
        keep(&mut accounts, changed(&posted));
        let transaction = Transaction {
            id,
            details,
            currency,
            is_repeated,
        };
        rows.push((user, transaction.clone()));
        Ok(TransactionRecorded {
            transaction,
            accounts: posted,
        })
    }

    /// The person's transaction and its account as they are now, archived or not.
    fn as_it_is(
        &self,
        rows: &[(UserId, Transaction)],
        user: UserId,
        id: TransactionId,
    ) -> Result<TransactionRecorded, CapitalError> {
        let transaction = rows[position(rows, user, id)?].1.clone();
        let accounts = lock(&self.accounts.rows);
        let row = account_as_it_is(&accounts, user, transaction.details.account)?;
        Ok(TransactionRecorded {
            transaction,
            accounts: Posted {
                account: row.account.clone(),
                left: None,
            },
        })
    }

    /// Refuses a filter that names what was never the person's.
    fn check_filter(&self, user: UserId, filter: &TransactionFilter) -> Result<(), CapitalError> {
        if let Some(account) = filter.account {
            account_as_it_is(&lock(&self.accounts.rows), user, account)?;
        }
        match filter.category {
            Some(CategoryFilter::Own(id)) if !self.categories.has(user, id) => {
                Err(CapitalError::CategoryNotFound)
            }
            _ => Ok(()),
        }
    }
}

/// Whether the transaction meets every part of the filter.
fn meets(details: &TransactionDetails, filter: &TransactionFilter) -> bool {
    filter.kind.is_none_or(|kind| details.kind() == kind)
        && filter.account.is_none_or(|id| details.account == id)
        && filter
            .category
            .is_none_or(|wanted| wanted.takes(details.category))
        && filter
            .month
            .as_ref()
            .is_none_or(|month| first_day_of(details.occurred_at, month) == month.month.first_day())
}

/// The first day of the month `at` falls in.
fn first_day_of(at: OffsetDateTime, month: &MonthInZone) -> Date {
    Month::of(day_in(&month.zone, at)).first_day()
}

/// The zone's offset. The fake knows two zones, with no database of them: `UTC`, and Bogotá for any
/// other.
fn offset_of(zone: &TimeZone) -> UtcOffset {
    if zone.as_str() == "UTC" {
        UtcOffset::UTC
    } else {
        BOGOTA
    }
}

/// The day `at` falls in.
pub(super) fn day_in(zone: &TimeZone, at: OffsetDateTime) -> Date {
    local_in(zone, at).date()
}

/// What a clock of the zone says at `at`.
pub(super) fn local_in(zone: &TimeZone, at: OffsetDateTime) -> PrimitiveDateTime {
    let local = at.to_offset(offset_of(zone));
    PrimitiveDateTime::new(local.date(), local.time())
}

/// The first instant of the day in the zone.
pub(super) fn start_of(zone: &TimeZone, day: Date) -> OffsetDateTime {
    day.midnight().assume_offset(offset_of(zone))
}

#[async_trait]
impl CashFlowStore for FakeTransactionStore {
    async fn day_in(&self, zone: &TimeZone, at: OffsetDateTime) -> Result<Date, CapitalError> {
        self.outage.check()?;
        Ok(day_in(zone, at))
    }

    async fn sums(
        &self,
        user: UserId,
        days: &DaysInZone,
    ) -> Result<Vec<CategorySum>, CapitalError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        let counted = rows.iter().filter(|(owner, kept)| {
            let day = day_in(&days.zone, kept.details.occurred_at);
            *owner == user && (days.first..=days.last).contains(&day)
        });
        let mut sums: Vec<CategorySum> = Vec::new();
        for (_, kept) in counted {
            let day = bogota_date(kept.details.occurred_at);
            let key = (kept.details.category, kept.currency, day);
            let amount = Figure::of_sum(kept.details.amount.amount());
            let amount = amount.map_err(CapitalError::too_large)?;
            let same = |sum: &&mut CategorySum| (sum.category, sum.currency, sum.day) == key;
            match sums.iter_mut().find(same) {
                Some(sum) => {
                    let added = sum.amount.checked_add(amount);
                    sum.amount = added.map_err(CapitalError::too_large)?;
                }
                None => sums.push(CategorySum {
                    category: kept.details.category,
                    currency: kept.currency,
                    day,
                    amount,
                }),
            }
        }
        Ok(sums)
    }
}

#[async_trait]
impl TransactionStore for FakeTransactionStore {
    async fn record(
        &self,
        user: UserId,
        attempt: Attempt<TransactionId, NewTransaction>,
        at: OffsetDateTime,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        self.outage.check()?;
        self.record_if(user, attempt, at, || Ok(()))
    }

    async fn edit(
        &self,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
        at: OffsetDateTime,
    ) -> Result<TransactionRecorded, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let index = position(&rows, user, id)?;
        let before = &rows[index].1.details;
        let mut accounts = lock(&self.accounts.rows);
        let write = LedgerWrite::Edit {
            before,
            after: &details,
        };
        let posted = decide(&accounts, user, write, at);
        let is_kept = before.category == details.category;
        if !is_kept && !matches!(posted, Err(CapitalError::AccountNotFound)) {
            self.categories.check(user, details.category)?;
        }
        let posted = posted?;
        keep(&mut accounts, changed(&posted));
        let transaction = Transaction {
            id,
            details,
            currency: posted.account.currency,
            is_repeated: rows[index].1.is_repeated,
        };
        rows[index].1 = transaction.clone();
        Ok(TransactionRecorded {
            transaction,
            accounts: posted,
        })
    }

    async fn delete(
        &self,
        user: UserId,
        id: TransactionId,
        at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let index = position(&rows, user, id)?;
        let mut accounts = lock(&self.accounts.rows);
        let write = LedgerWrite::Delete(&rows[index].1.details);
        let posted = decide(&accounts, user, write, at)?;
        keep(&mut accounts, changed(&posted));
        rows.remove(index);
        let claims = &self.accounts.claims;
        let claim = ClaimId::from_uuid(id.as_uuid());
        claims.delete(user, claim, at);
        Ok(posted.account)
    }

    async fn list(
        &self,
        user: UserId,
        filter: TransactionFilter,
        limit: PageLimit,
        after: Option<TransactionKey>,
    ) -> Result<Page<Transaction>, CapitalError> {
        self.outage.check()?;
        self.check_filter(user, &filter)?;
        let mut read: Vec<Transaction> = lock(&self.rows)
            .iter()
            .filter(|(owner, _)| *owner == user)
            .map(|(_, transaction)| transaction.clone())
            .filter(|kept| meets(&kept.details, &filter))
            .filter(|kept| after.is_none_or(|after| TransactionKey::of(kept) < after))
            .collect();
        read.sort_by_key(|kept| Reverse(TransactionKey::of(kept)));
        read.truncate(limit.get() as usize + 1);
        transaction::page_of(read, limit)
    }
}

/// The zones people have set; Bogotá's for anyone else.
#[derive(Debug, Default)]
pub struct FakePersonZone {
    zones: Mutex<BTreeMap<UserId, TimeZone>>,
    pub outage: Outage,
}

impl FakePersonZone {
    pub fn set(&self, user: UserId, zone: TimeZone) {
        lock(&self.zones).insert(user, zone);
    }

    /// The person's zone, as the store of what repeats reads it, whatever the outage of settings.
    pub(super) fn zone_of(&self, user: UserId) -> TimeZone {
        let zone = lock(&self.zones).get(&user).cloned();
        zone.unwrap_or(TimeZone::DEFAULT)
    }
}

#[async_trait]
impl PersonZone for FakePersonZone {
    async fn of(&self, user: UserId) -> Result<TimeZone, CapitalError> {
        self.outage.check()?;
        Ok(self.zone_of(user))
    }
}
