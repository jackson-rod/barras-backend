//! The fake of `TransferStore`.

use std::cmp::Reverse;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::{Page, PageLimit, UserId};
use time::OffsetDateTime;

use super::{FakeAccountStore, Outage, account_as_it_is, active_of, keep, lock};
use crate::domain::account::AccountId;
use crate::domain::activity::{ACTIVITY_LIMIT, TransferActivity};
use crate::domain::claim::{Attempt, ClaimId, Made};
use crate::domain::errors::CapitalError;
use crate::domain::transfer::{
    self, NewTransfer, Transfer, TransferId, TransferKey, TransferSides, Transferred,
};
use crate::domain::{limits, record_key};
use crate::ports::TransferStore;

/// Where the person's transfer is.
fn position(
    rows: &[(UserId, Transfer)],
    user: UserId,
    id: TransferId,
) -> Result<usize, CapitalError> {
    rows.iter()
        .position(|(owner, kept)| *owner == user && kept.id == id)
        .ok_or(CapitalError::TransferNotFound)
}

/// Every person's transfers, over the accounts another fake holds.
#[derive(Debug, Default)]
pub struct FakeTransferStore {
    accounts: Arc<FakeAccountStore>,
    rows: Mutex<Vec<(UserId, Transfer)>>,
    pub outage: Outage,
}

impl FakeTransferStore {
    pub fn over(accounts: Arc<FakeAccountStore>) -> Self {
        Self {
            accounts,
            ..Self::default()
        }
    }

    /// Gives the person `count` more transfers like `made`, whose id they share.
    pub fn repeat(&self, user: UserId, made: &Transfer, count: usize) {
        let more = std::iter::repeat_n((user, made.clone()), count);
        lock(&self.rows).extend(more);
    }

    /// The person's transfer and both its accounts as they are now, archived or not.
    fn as_it_is(
        &self,
        rows: &[(UserId, Transfer)],
        user: UserId,
        id: TransferId,
    ) -> Result<Transferred, CapitalError> {
        let transfer = rows[position(rows, user, id)?].1.clone();
        let accounts = lock(&self.accounts.rows);
        let side = |id| account_as_it_is(&accounts, user, id).map(|row| row.account.clone());
        let sides = TransferSides {
            from: side(transfer.money.accounts.from())?,
            to: side(transfer.money.accounts.to())?,
        };
        Ok(Transferred { transfer, sides })
    }

    /// The person's newest transfers, as Home reads them, each with its accounts' names, archived
    /// or not.
    pub(super) fn latest(&self, user: UserId) -> Vec<TransferActivity> {
        let rows = lock(&self.rows);
        let accounts = lock(&self.accounts.rows);
        let name_of = |id| {
            let row = account_as_it_is(&accounts, user, id).ok()?;
            Some(row.account.name.clone())
        };
        let own = rows.iter().filter(|(owner, _)| *owner == user);
        let mut latest: Vec<&Transfer> = own.map(|(_, kept)| kept).collect();
        latest.sort_by_key(|kept| Reverse(TransferKey::of(kept)));
        let latest = latest.into_iter().take(ACTIVITY_LIMIT);
        latest
            .filter_map(|kept| {
                Some(TransferActivity {
                    id: kept.id,
                    money: kept.money,
                    from_name: name_of(kept.money.accounts.from())?,
                    to_name: name_of(kept.money.accounts.to())?,
                    sent_currency: kept.sent_currency,
                    received_currency: kept.received_currency,
                    occurred_at: kept.occurred_at,
                })
            })
            .collect()
    }
}

#[async_trait]
impl TransferStore for FakeTransferStore {
    async fn record(
        &self,
        user: UserId,
        attempt: Attempt<TransferId, NewTransfer>,
        at: OffsetDateTime,
    ) -> Result<Made<Transferred>, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let id = attempt.id;
        let claim = ClaimId::from_uuid(id.as_uuid());
        let claims = &self.accounts.claims;
        if claims.is_repeat(user, claim, &attempt.sent)? {
            return self.as_it_is(&rows, user, id).map(Made::Repeat);
        }
        let new = attempt.judged?;
        let kept = rows.iter().filter(|(owner, _)| *owner == user).count();
        limits::may_record_transfer(kept, claims.deleted(user, at))?;
        let mut accounts = lock(&self.accounts.rows);
        let done = transfer::record(id, new, &active_of(&accounts, user), at)?;
        // One that `repeat` gave the person holds its id with no claim.
        if rows.iter().any(|(_, kept)| kept.id == id) {
            return Err(CapitalError::RecordIdTaken);
        }
        keep(&mut accounts, [&done.sides.from, &done.sides.to]);
        rows.push((user, done.transfer.clone()));
        claims.keep(user, claim, attempt.sent);
        Ok(Made::First(done))
    }

    async fn delete(
        &self,
        user: UserId,
        id: TransferId,
        at: OffsetDateTime,
    ) -> Result<TransferSides, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let index = position(&rows, user, id)?;
        let mut accounts = lock(&self.accounts.rows);
        let sides = transfer::undo(rows[index].1.money, &active_of(&accounts, user), at)?;
        keep(&mut accounts, [&sides.from, &sides.to]);
        rows.remove(index);
        let claim = ClaimId::from_uuid(id.as_uuid());
        let claims = &self.accounts.claims;
        claims.delete(user, claim, at);
        Ok(sides)
    }

    async fn list(
        &self,
        user: UserId,
        account: Option<AccountId>,
        limit: PageLimit,
        after: Option<TransferKey>,
    ) -> Result<Page<Transfer>, CapitalError> {
        self.outage.check()?;
        if let Some(account) = account {
            account_as_it_is(&lock(&self.accounts.rows), user, account)?;
        }
        let rows = lock(&self.rows);
        let mut read: Vec<Transfer> = rows
            .iter()
            .filter(|(owner, _)| *owner == user)
            .map(|(_, kept)| kept)
            .filter(|kept| account.is_none_or(|id| kept.money.accounts.ids().contains(&id)))
            .filter(|kept| after.is_none_or(|after| TransferKey::of(kept) < after))
            .cloned()
            .collect();
        read.sort_by_key(|kept| Reverse(TransferKey::of(kept)));
        read.truncate(limit.get() as usize + 1);
        record_key::page_of(read, limit, TransferKey::of)
    }
}
