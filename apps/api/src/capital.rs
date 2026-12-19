//! Capital's ports as `barras-api` wires them (BAR-23 plan S9): Postgres keeps a person's
//! accounts, on the pools.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::CapitalUseCases;
use barras_adapter_postgres::{CapitalAccountRepository, Pools};
use barras_capital::application::{ArchiveAccount, CreateAccount, ListAccounts, UpdateAccount};
use barras_capital::domain::account::{Account, AccountChange, AccountId, NewAccount};
use barras_capital::domain::errors::CapitalError;
use barras_capital::ports::AccountStore;
use barras_kernel::{Clock, SystemClock, UserId};
use time::OffsetDateTime;

/// Every port capital's use cases take, and the clock they read.
pub struct CapitalPorts {
    accounts: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
}

impl CapitalPorts {
    /// The accounts' store on `pools`, at the time `clock` gives: identity's own, in the binary.
    /// Nothing connects until the store is used.
    pub fn wire(pools: &Pools, clock: Arc<dyn Clock>) -> Self {
        Self {
            accounts: Arc::new(CapitalAccountRepository::new(pools)),
            clock,
        }
    }

    /// A store that answers unavailable, for an app that serves nothing, as the one that writes
    /// the OpenAPI document.
    pub fn offline() -> Self {
        Self {
            accounts: Arc::new(Unwired),
            clock: Arc::new(SystemClock),
        }
    }

    /// The use cases of the routes of accounts, on these ports.
    pub(crate) fn use_cases(self) -> CapitalUseCases {
        CapitalUseCases {
            list_accounts: ListAccounts {
                accounts: Arc::clone(&self.accounts),
            },
            create_account: CreateAccount {
                accounts: Arc::clone(&self.accounts),
                clock: Arc::clone(&self.clock),
            },
            update_account: UpdateAccount {
                accounts: Arc::clone(&self.accounts),
                clock: Arc::clone(&self.clock),
            },
            archive_account: ArchiveAccount {
                accounts: self.accounts,
                clock: self.clock,
            },
        }
    }
}

/// The store of the offline app, which answers each call unavailable.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("capital is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

fn unavailable() -> CapitalError {
    CapitalError::Unavailable(Box::new(Unwired))
}

#[async_trait]
impl AccountStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<Vec<Account>, CapitalError> {
        Err(unavailable())
    }

    async fn create(
        &self,
        _user: UserId,
        _new: NewAccount,
        _at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        Err(unavailable())
    }

    async fn update(
        &self,
        _user: UserId,
        _id: AccountId,
        _change: AccountChange,
        _at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        Err(unavailable())
    }

    async fn archive(
        &self,
        _user: UserId,
        _id: AccountId,
        _at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests;
