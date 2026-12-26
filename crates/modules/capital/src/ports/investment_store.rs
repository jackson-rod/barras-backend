//! `InvestmentStore`: where a person's investments and the movements of each are kept.

use async_trait::async_trait;
use barras_kernel::{Page, PageLimit, UserId};
use time::OffsetDateTime;

use crate::domain::account::Account;
use crate::domain::claim::{Attempt, Made};
use crate::domain::errors::CapitalError;
use crate::domain::investment::{Investment, InvestmentChange, InvestmentId, NewInvestment};
use crate::domain::movement::{Movement, MovementId};
use crate::domain::movement_account::NamedAccount;
use crate::domain::movement_key::MovementKey;
use crate::domain::place::Kept;

/// A person's investments and their movements. Each write is one step, as
/// [`AccountStore`](crate::ports::AccountStore)'s are: the Postgres adapter runs it in one
/// transaction and decides inside it with the domain's function (ADR-0039), and a write that is
/// refused changes nothing. The write happens at `at`, which becomes the investment's last-changed
/// time.
///
/// `update`, `archive`, `record` and `delete` take the lock of the investment's row before they
/// read anything they decide on, its movements included, and hold it until they commit. So two of
/// them on one investment run one after the other, each on what the other left: two sales never
/// both spend one holding, and a deposit never lands in an investment being archived.
///
/// An investment of another person or an archived one is not found, as one that does not exist: no
/// answer tells the three apart, and no id reaches another person's data.
#[async_trait]
pub trait InvestmentStore: Send + Sync {
    /// The person's active investments, oldest first, then by id.
    async fn list(&self, user: UserId) -> Result<Vec<Investment>, CapitalError>;

    /// Those of `ids` that are the person's, archived or not, in any order. It is read right after
    /// a write that may have changed them, so it sees every write that has ended.
    async fn among(
        &self,
        user: UserId,
        ids: &[InvestmentId],
    ) -> Result<Vec<Kept<Investment>>, CapitalError>;

    /// Claims the id the app gave, which `claim::decide` judges when it is claimed already. A first
    /// try is as its use case judged it, and opens the investment for the person, unless their
    /// active ones have reached the limit (`limits::may_add_investment`): two creates of one person
    /// at once never pass it together. A repeat answers it as it is now, archived or not, and opens
    /// nothing.
    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<InvestmentId, NewInvestment>,
        at: OffsetDateTime,
    ) -> Result<Made<Investment>, CapitalError>;

    /// Applies the change to the person's active investment (`Investment::changed`).
    async fn update(
        &self,
        user: UserId,
        id: InvestmentId,
        change: InvestmentChange,
        at: OffsetDateTime,
    ) -> Result<Investment, CapitalError>;

    /// Archives the person's active investment, once it holds nothing
    /// (`limits::may_archive_investment`).
    async fn archive(
        &self,
        user: UserId,
        id: InvestmentId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError>;

    /// Adds `movement` to the person's active investment, and stores the figures that all its
    /// movements then give it. It decides in this order: the investment is found, its movements
    /// leave room for one more, as do the records the person deleted since `claim::spent_before`
    /// (`limits::may_add_movement`), and `holding::replay` takes them all,
    /// this one included. With an `account` named, it then holds that account, the person's active one
    /// of that id or `AccountNotFound`, decides with `movement_account::record`, and stores the
    /// account beside the movement.
    ///
    /// The movement is made once under the id of `attempt`, as
    /// [`TransactionStore::record`](crate::ports::TransactionStore::record) makes a transaction: a
    /// repeat answers it with its investment and its account as they are now, archived or not, and
    /// for a first try `judged` is read before anything above.
    ///
    /// This and `delete` hold the person first, then the claim of the movement's id, then the
    /// investment's row, then the account's, as every write of a balance does (BAR-114 plan R8).
    ///
    /// The movement's own instant is when it happened; `at` is when it is recorded.
    async fn record(
        &self,
        user: UserId,
        id: InvestmentId,
        attempt: Attempt<MovementId, Movement>,
        account: Option<NamedAccount>,
        at: OffsetDateTime,
    ) -> Result<Made<Recorded>, CapitalError>;

    /// Deletes a movement of the person's active investment, stores the figures that the rest give
    /// it, and answers the investment after it, with the account the movement had named, if any, as
    /// `movement_account::undo` leaves it, archived since or not. It decides in this order: the investment is found,
    /// the movement is one of its own, else `MovementNotFound`, and `holding::replay` takes the
    /// rest. The movement's id stays claimed, as a deleted transaction's does.
    async fn delete(
        &self,
        user: UserId,
        id: InvestmentId,
        movement: MovementId,
        at: OffsetDateTime,
    ) -> Result<Unrecorded, CapitalError>;

    /// A page of the movements of the person's active investment, newest first in the order of
    /// [`MovementKey`], from the first one past `after`, or from the newest. `after` is a position:
    /// the movement it was taken from may be gone. One statement reads the investment and one
    /// movement more than `limit`, and `movement_key::page_of` makes the page of them.
    async fn movements(
        &self,
        user: UserId,
        id: InvestmentId,
        limit: PageLimit,
        after: Option<MovementKey>,
    ) -> Result<Page<Movement>, CapitalError>;
}

/// A movement as it was stored, its investment after it, and the account it named after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub movement: Movement,
    pub investment: Investment,
    pub account: Option<Account>,
}

/// What a deleted movement had moved, without it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unrecorded {
    pub investment: Investment,
    /// The account the movement had named.
    pub account: Option<Account>,
}
