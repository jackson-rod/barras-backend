//! Capital's ports as `barras-api` wires them (BAR-23 plan S9, BAR-24 plan S11): Postgres keeps a
//! person's accounts, and their investments with their movements, on the pools.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::CapitalUseCases;
use barras_adapter_postgres::{CapitalAccountRepository, CapitalInvestmentRepository, Pools};
use barras_capital::application::{
    ArchiveAccount, ArchiveInvestment, CreateAccount, CreateInvestment, DeleteMovement,
    ListAccounts, ListInvestments, ListMovements, RecordMovement, UpdateAccount, UpdateInvestment,
};
use barras_capital::domain::account::{Account, AccountChange, AccountId, NewAccount};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::investment::{
    Investment, InvestmentChange, InvestmentId, NewInvestment,
};
use barras_capital::domain::movement::{Movement, MovementId};
use barras_capital::domain::movement_key::MovementKey;
use barras_capital::ports::{AccountStore, InvestmentStore, Recorded};
use barras_kernel::{Clock, Page, PageLimit, SystemClock, UserId};
use time::OffsetDateTime;

/// Every port capital's use cases take, and the clock they read.
pub struct CapitalPorts {
    accounts: Arc<dyn AccountStore>,
    investments: Arc<dyn InvestmentStore>,
    clock: Arc<dyn Clock>,
}

impl CapitalPorts {
    /// The stores on `pools`, at the time `clock` gives: identity's own, in the binary. Nothing
    /// connects until a store is used.
    pub fn wire(pools: &Pools, clock: Arc<dyn Clock>) -> Self {
        Self {
            accounts: Arc::new(CapitalAccountRepository::new(pools)),
            investments: Arc::new(CapitalInvestmentRepository::new(pools)),
            clock,
        }
    }

    /// Stores that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        Self {
            accounts: Arc::new(Unwired),
            investments: Arc::new(Unwired),
            clock: Arc::new(SystemClock),
        }
    }

    /// The use cases of the routes of capital, on these ports.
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
                clock: Arc::clone(&self.clock),
            },
            list_investments: ListInvestments {
                investments: Arc::clone(&self.investments),
            },
            create_investment: CreateInvestment {
                investments: Arc::clone(&self.investments),
                clock: Arc::clone(&self.clock),
            },
            update_investment: UpdateInvestment {
                investments: Arc::clone(&self.investments),
                clock: Arc::clone(&self.clock),
            },
            archive_investment: ArchiveInvestment {
                investments: Arc::clone(&self.investments),
                clock: Arc::clone(&self.clock),
            },
            record_movement: RecordMovement {
                investments: Arc::clone(&self.investments),
                clock: Arc::clone(&self.clock),
            },
            delete_movement: DeleteMovement {
                investments: Arc::clone(&self.investments),
                clock: self.clock,
            },
            list_movements: ListMovements {
                investments: self.investments,
            },
        }
    }
}

/// Both stores of the offline app, which answers each call unavailable.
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

#[async_trait]
impl InvestmentStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<Vec<Investment>, CapitalError> {
        Err(unavailable())
    }

    async fn create(
        &self,
        _user: UserId,
        _new: NewInvestment,
        _at: OffsetDateTime,
    ) -> Result<Investment, CapitalError> {
        Err(unavailable())
    }

    async fn update(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _change: InvestmentChange,
        _at: OffsetDateTime,
    ) -> Result<Investment, CapitalError> {
        Err(unavailable())
    }

    async fn archive(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        Err(unavailable())
    }

    async fn record(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _movement: Movement,
        _at: OffsetDateTime,
    ) -> Result<Recorded, CapitalError> {
        Err(unavailable())
    }

    async fn delete(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _movement: MovementId,
        _at: OffsetDateTime,
    ) -> Result<Investment, CapitalError> {
        Err(unavailable())
    }

    async fn movements(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _limit: PageLimit,
        _after: Option<MovementKey>,
    ) -> Result<Page<Movement>, CapitalError> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests;
