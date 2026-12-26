//! `AccountStore`, where a person's accounts live (BAR-23 plan S3).

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::account::{Account, AccountChange, AccountId, NewAccount};
use crate::domain::claim::{Attempt, Made};
use crate::domain::errors::CapitalError;
use crate::domain::place::Kept;

/// A person's accounts. Each write is one step, which the Postgres adapter runs in one
/// transaction, and decides inside it with the domain's function, so that two requests at once
/// cannot both pass a limit (ADR-0039). A write happens at `at`, the time the use case read from
/// the kernel's `Clock`. An account of another person, an archived one or none at all is
/// `AccountNotFound`, alike; every failure of the store is `Unavailable`.
#[async_trait]
pub trait AccountStore: Send + Sync {
    /// The person's active accounts, oldest first, then by id.
    async fn list(&self, user: UserId) -> Result<Vec<Account>, CapitalError>;

    /// Those of `ids` that are the person's, archived or not, in any order. It is read right after
    /// a write that may have changed them, so it sees every write that has ended.
    async fn among(
        &self,
        user: UserId,
        ids: &[AccountId],
    ) -> Result<Vec<Kept<Account>>, CapitalError>;

    /// Claims the id the app gave, which `claim::decide` judges when it is claimed already. A first
    /// try is as its use case judged it: it counts the person's active accounts, decides with
    /// `limits::may_add`, then creates the account and answers it. A repeat answers it as it is
    /// now, archived or not, and creates nothing.
    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<AccountId, NewAccount>,
        at: OffsetDateTime,
    ) -> Result<Made<Account>, CapitalError>;

    /// Reads the person's active account, applies the change with `Account::changed`, which
    /// judges the institution and the balance against the stored kind, and answers the account.
    async fn update(
        &self,
        user: UserId,
        id: AccountId,
        change: AccountChange,
        at: OffsetDateTime,
    ) -> Result<Account, CapitalError>;

    /// Reads the person's active account, decides with `limits::may_archive`, then archives it.
    async fn archive(
        &self,
        user: UserId,
        id: AccountId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError>;
}
