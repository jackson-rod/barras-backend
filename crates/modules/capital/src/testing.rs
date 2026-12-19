//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. Each keeps to its port's contract as the Postgres adapter will: a write decides with
//! the domain's function inside its step, an account of another person or an archived one is not
//! found, and the list holds the active accounts alone, oldest first, then by id.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::{FixedClock, UserId};
use thiserror::Error;
use time::OffsetDateTime;

use crate::application::{ArchiveAccount, CreateAccount, ListAccounts, UpdateAccount};
use crate::domain::account::{Account, AccountChange, AccountId, NewAccount};
use crate::domain::errors::CapitalError;
use crate::domain::limits;
use crate::ports::AccountStore;

// A test that panics while it holds a lock leaves the data as it was, which is all a fake needs.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a fake's outage gives as the source of its error.
#[derive(Debug, Error)]
#[error("the fake is down")]
struct Down;

/// A switch that makes a fake fail as its system would while it is down: with `Unavailable`.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    pub fn set(&self, down: bool) {
        self.0.store(down, Ordering::SeqCst);
    }

    fn check(&self) -> Result<(), CapitalError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(CapitalError::Unavailable(Box::new(Down)));
        }
        Ok(())
    }
}

/// An account with its person, and when it was archived, as the table `accounts` keeps it.
#[derive(Debug)]
struct Row {
    user: UserId,
    account: Account,
    archived_at: Option<OffsetDateTime>,
}

impl Row {
    fn is_active_of(&self, user: UserId) -> bool {
        self.user == user && self.archived_at.is_none()
    }
}

/// The person's active account with that id, as a write finds it.
fn active(rows: &mut [Row], user: UserId, id: AccountId) -> Result<&mut Row, CapitalError> {
    rows.iter_mut()
        .find(|row| row.is_active_of(user) && row.account.id == id)
        .ok_or(CapitalError::AccountNotFound)
}

/// Every person's accounts, archived ones included.
#[derive(Debug, Default)]
pub struct FakeAccountStore {
    rows: Mutex<Vec<Row>>,
    pub outage: Outage,
}

#[async_trait]
impl AccountStore for FakeAccountStore {
    async fn list(&self, user: UserId) -> Result<Vec<Account>, CapitalError> {
        self.outage.check()?;
        let mut accounts: Vec<Account> = lock(&self.rows)
            .iter()
            .filter(|row| row.is_active_of(user))
            .map(|row| row.account.clone())
            .collect();
        accounts.sort_by_key(|account| (account.created_at, account.id));
        Ok(accounts)
    }

    async fn create(
        &self,
        user: UserId,
        new: NewAccount,
        at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        limits::may_add(rows.iter().filter(|row| row.is_active_of(user)).count())?;
        let account = new.open(at);
        rows.push(Row {
            user,
            account: account.clone(),
            archived_at: None,
        });
        Ok(account)
    }

    async fn update(
        &self,
        user: UserId,
        id: AccountId,
        change: AccountChange,
        at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let row = active(&mut rows, user, id)?;
        row.account = row.account.clone().changed(change, at)?;
        Ok(row.account.clone())
    }

    async fn archive(
        &self,
        user: UserId,
        id: AccountId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let row = active(&mut rows, user, id)?;
        limits::may_archive(row.account.balance)?;
        row.archived_at = Some(at);
        Ok(())
    }
}

/// Every fake, at the Unix epoch, and the module's use cases built on them.
pub struct Fakes {
    pub clock: Arc<FixedClock>,
    pub accounts: Arc<FakeAccountStore>,
}

impl Default for Fakes {
    fn default() -> Self {
        Self {
            clock: Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH)),
            accounts: Arc::default(),
        }
    }
}

impl Fakes {
    pub fn list_accounts(&self) -> ListAccounts {
        ListAccounts {
            accounts: self.accounts.clone(),
        }
    }

    pub fn create_account(&self) -> CreateAccount {
        CreateAccount {
            accounts: self.accounts.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn update_account(&self) -> UpdateAccount {
        UpdateAccount {
            accounts: self.accounts.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn archive_account(&self) -> ArchiveAccount {
        ArchiveAccount {
            accounts: self.accounts.clone(),
            clock: self.clock.clone(),
        }
    }
}
