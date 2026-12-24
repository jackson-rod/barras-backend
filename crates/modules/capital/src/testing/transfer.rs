//! The fake of `TransferStore`.

use std::cmp::Reverse;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::{Page, PageLimit, UserId};
use time::OffsetDateTime;

use super::{FakeAccountStore, Outage, active_of, keep, lock};
use crate::domain::account::AccountId;
use crate::domain::activity::{ACTIVITY_LIMIT, TransferActivity};
use crate::domain::errors::CapitalError;
use crate::domain::transfer::{
    self, NewTransfer, Transfer, TransferId, TransferKey, TransferSides, Transferred,
};
use crate::domain::{limits, record_key};
use crate::ports::TransferStore;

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

    /// The person's newest transfers, as Home reads them, each with its accounts' names, archived
    /// or not.
    pub(super) fn latest(&self, user: UserId) -> Vec<TransferActivity> {
        let rows = lock(&self.rows);
        let accounts = lock(&self.accounts.rows);
        let name_of = |id| {
            let row = accounts.iter().find(|row| row.account.id == id)?;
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
        id: TransferId,
        new: NewTransfer,
        at: OffsetDateTime,
    ) -> Result<Transferred, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        limits::may_record_transfer(rows.iter().filter(|(owner, _)| *owner == user).count())?;
        let mut accounts = lock(&self.accounts.rows);
        let done = transfer::record(id, new, &active_of(&accounts, user), at)?;
        keep(&mut accounts, [&done.sides.from, &done.sides.to]);
        rows.push((user, done.transfer.clone()));
        Ok(done)
    }

    async fn delete(
        &self,
        user: UserId,
        id: TransferId,
        at: OffsetDateTime,
    ) -> Result<TransferSides, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let index = rows
            .iter()
            .position(|(owner, kept)| *owner == user && kept.id == id)
            .ok_or(CapitalError::TransferNotFound)?;
        let mut accounts = lock(&self.accounts.rows);
        let sides = transfer::undo(rows[index].1.money, &active_of(&accounts, user), at)?;
        keep(&mut accounts, [&sides.from, &sides.to]);
        rows.remove(index);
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
        if let Some(account) = account
            && !lock(&self.accounts.rows)
                .iter()
                .any(|row| row.user == user && row.account.id == account)
        {
            return Err(CapitalError::AccountNotFound);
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
