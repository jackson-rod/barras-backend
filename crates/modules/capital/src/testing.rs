//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. Each keeps to its port's contract as the Postgres adapter will: a write decides with
//! the domain's functions inside its step, in the port's order, and changes nothing when one of
//! them refuses it; an account or an investment of another person, or an archived one, is not
//! found; a list holds the active ones alone, oldest first, then by id, and `among` the archived too; a batch of snapshots
//! reads what the other two hold; and Home reads what all three do.

mod category;
mod claims;
mod dashboard;
mod draft;
mod reading_limits;
mod repetition;
mod transaction;
mod transfer;

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::claim::FakeClaims;
use barras_kernel::{Currency, FixedClock, InstrumentId, Money, Page, PageLimit, UserId};
use rust_decimal::Decimal;
use thiserror::Error;
use time::{Date, OffsetDateTime};

use crate::application::{
    ArchiveAccount, ArchiveCategory, ArchiveInvestment, ChangeRepetition, ConfirmDraft,
    ConvertSums, CreateAccount, CreateCategory, CreateInvestment, DeleteMovement,
    DeleteTransaction, DeleteTransfer, DiscardDraft, EditTransaction, ExpireDrafts, GetDashboard,
    GetDraft, GetMonth, GetPlaceCurrencies, GetPlaces, GetSpending, KeepReading, ListAccounts,
    ListCategories, ListDrafts, ListInvestments, ListMovements, ListRepetitions, ListTransactions,
    ListTransfers, ReadReceipt, RecordMovement, RecordRepetitions, RecordSnapshots,
    RecordTransaction, RecordTransfer, RenameCategory, StopRepetition, UpdateAccount,
    UpdateInvestment,
};
use crate::domain::account::{Account, AccountChange, AccountId, NewAccount};
use crate::domain::amount::Value;
use crate::domain::asset_class::AssetClass;
use crate::domain::balance::Balance;
use crate::domain::claim::{Attempt, ClaimId, Made};
use crate::domain::errors::CapitalError;
use crate::domain::investment::{Investment, InvestmentChange, InvestmentId, NewInvestment};
use crate::domain::linking::ListedInstrument;
use crate::domain::movement::{Movement, MovementId};
use crate::domain::movement_account::{self, NamedAccount};
use crate::domain::movement_key::{self, MovementKey};
use crate::domain::place::Kept;
use crate::domain::valuation::InstrumentClose;
use crate::domain::{holding, limits};
use crate::ports::{
    AccountStore, InstrumentCatalog, InvestmentStore, Recorded, SnapshotBatch, SnapshotStore,
    Unrecorded,
};

pub use category::FakeCategoryStore;
pub use claims::{
    account_attempt, investment_attempt, movement_attempt, transaction_attempt, transfer_attempt,
};
pub use dashboard::{
    FAKE_MARKET_SOURCE, FakeDashboardStore, FakeDayCloses, FakeExchangeRates, FakeMarketPrices,
};
pub use draft::{FakeDraftStore, FakeFingerprints};
pub use reading_limits::FakeReadingLimits;
pub use repetition::FakeRepetitionStore;
pub use transaction::{FakePersonZone, FakeTransactionStore};
pub use transfer::FakeTransferStore;

// A test that panics while it holds a lock leaves the data as it was, which is all a fake needs.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The person's active accounts, those a write may lock.
fn active_of(accounts: &[AccountRow], user: UserId) -> Vec<Account> {
    let active = accounts.iter().filter(|row| row.is_active_of(user));
    active.map(|row| row.account.clone()).collect()
}

/// Keeps the accounts as a write leaves them.
fn keep<'a>(accounts: &mut [AccountRow], after: impl IntoIterator<Item = &'a Account>) {
    for changed in after {
        for row in accounts
            .iter_mut()
            .filter(|row| row.account.id == changed.id)
        {
            row.account = changed.clone();
        }
    }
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
struct AccountRow {
    user: UserId,
    account: Account,
    archived_at: Option<OffsetDateTime>,
}

impl AccountRow {
    fn is_active_of(&self, user: UserId) -> bool {
        self.user == user && self.archived_at.is_none()
    }
}

/// The person's active account with that id, as a write finds it.
fn active_account(
    rows: &mut [AccountRow],
    user: UserId,
    id: AccountId,
) -> Result<&mut AccountRow, CapitalError> {
    rows.iter_mut()
        .find(|row| row.is_active_of(user) && row.account.id == id)
        .ok_or(CapitalError::AccountNotFound)
}

/// The person's account with that id, archived or not, as a repeat answers it.
fn account_as_it_is(
    accounts: &[AccountRow],
    user: UserId,
    id: AccountId,
) -> Result<&AccountRow, CapitalError> {
    accounts
        .iter()
        .find(|row| row.user == user && row.account.id == id)
        .ok_or(CapitalError::AccountNotFound)
}

/// Every person's accounts, archived ones included, and the claims of the ids of every record,
/// here since each store of a record holds this one.
#[derive(Debug, Default)]
pub struct FakeAccountStore {
    rows: Mutex<Vec<AccountRow>>,
    claims: FakeClaims,
    pub outage: Outage,
}

impl FakeAccountStore {
    /// Leaves the person `count` claims of records deleted at `at`, as that many deletions would.
    pub fn delete_more(&self, user: UserId, count: usize, at: OffsetDateTime) {
        self.claims.delete_more(user, count, at);
    }

    fn is_active(&self, user: UserId, id: AccountId) -> bool {
        active_account(&mut lock(&self.rows), user, id).is_ok()
    }

    /// Leaves the account at `balance` as its transactions would have, from `opening`. It panics
    /// on an id that names no account.
    #[allow(clippy::expect_used)] // test support: a test names an account it opened
    pub fn hold(&self, id: AccountId, opening: Option<Balance>, balance: Balance) {
        let mut rows = lock(&self.rows);
        let row = rows.iter_mut().find(|row| row.account.id == id);
        let account = &mut row.expect("the account is open").account;
        account.opening_balance = opening;
        account.balance = balance;
    }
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

    async fn among(
        &self,
        user: UserId,
        ids: &[AccountId],
    ) -> Result<Vec<Kept<Account>>, CapitalError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        let own = rows.iter().filter(|row| row.user == user);
        let named = own.filter(|row| ids.contains(&row.account.id));
        let kept = named.map(|row| Kept {
            record: row.account.clone(),
            is_archived: row.archived_at.is_some(),
        });
        Ok(kept.collect())
    }

    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<AccountId, NewAccount>,
        at: OffsetDateTime,
    ) -> Result<Made<Account>, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let claim = ClaimId::from_uuid(attempt.id.as_uuid());
        if self.claims.is_repeat(user, claim, &attempt.sent)? {
            let row = account_as_it_is(&rows, user, attempt.id)?;
            return Ok(Made::Repeat(row.account.clone()));
        }
        let new = attempt.judged?;
        let active = rows.iter().filter(|row| row.is_active_of(user)).count();
        let all = rows.iter().filter(|row| row.user == user).count();
        limits::may_add(active, all)?;
        let account = new.open(at);
        rows.push(AccountRow {
            user,
            account: account.clone(),
            archived_at: None,
        });
        self.claims.keep(user, claim, attempt.sent);
        Ok(Made::First(account))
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
        let row = active_account(&mut rows, user, id)?;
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
        let row = active_account(&mut rows, user, id)?;
        limits::may_archive(row.account.balance)?;
        row.archived_at = Some(at);
        Ok(())
    }
}

/// An investment with its person, its movements and when it was archived, as the tables
/// `investments` and `investment_movements` keep them.
#[derive(Debug)]
struct InvestmentRow {
    user: UserId,
    investment: Investment,
    movements: Vec<Movement>,
    archived_at: Option<OffsetDateTime>,
}

impl InvestmentRow {
    fn is_active_of(&self, user: UserId) -> bool {
        self.user == user && self.archived_at.is_none()
    }

    /// Makes `movements` the investment's, with the figures they give it, or changes nothing when
    /// the replay refuses them.
    fn hold(
        &mut self,
        movements: Vec<Movement>,
        at: OffsetDateTime,
    ) -> Result<Investment, CapitalError> {
        let figures = holding::replay(self.investment.class, &movements)?;
        self.movements = movements;
        self.investment.quantity = figures.quantity;
        self.investment.last_price = figures.last_price;
        self.investment.value = figures.value;
        self.investment.updated_at = at;
        Ok(self.investment.clone())
    }
}

/// The person's active investment with that id, as every method but `list` and `create` finds it.
fn active_investment(
    rows: &mut [InvestmentRow],
    user: UserId,
    id: InvestmentId,
) -> Result<&mut InvestmentRow, CapitalError> {
    rows.iter_mut()
        .find(|row| row.is_active_of(user) && row.investment.id == id)
        .ok_or(CapitalError::InvestmentNotFound)
}

/// The person's investment with that id, archived or not, as a repeat answers it.
fn investment_as_it_is(
    rows: &[InvestmentRow],
    user: UserId,
    id: InvestmentId,
) -> Result<&InvestmentRow, CapitalError> {
    rows.iter()
        .find(|row| row.user == user && row.investment.id == id)
        .ok_or(CapitalError::InvestmentNotFound)
}

/// Every person's investments with their movements, archived ones included, over the accounts
/// another fake holds.
#[derive(Debug, Default)]
pub struct FakeInvestmentStore {
    accounts: Arc<FakeAccountStore>,
    rows: Mutex<Vec<InvestmentRow>>,
    pub outage: Outage,
}

impl FakeInvestmentStore {
    pub fn over(accounts: Arc<FakeAccountStore>) -> Self {
        Self {
            accounts,
            ..Self::default()
        }
    }

    /// The movement of the person's investment, with it and its account as they are now, archived or
    /// not.
    fn recorded_as_it_is(
        &self,
        rows: &[InvestmentRow],
        user: UserId,
        id: InvestmentId,
        movement: MovementId,
    ) -> Result<Recorded, CapitalError> {
        let row = investment_as_it_is(rows, user, id)?;
        let movement = row.movements.iter().find(|kept| kept.id() == movement);
        let movement = *movement.ok_or(CapitalError::MovementNotFound)?;
        let accounts = lock(&self.accounts.rows);
        let account = movement
            .account()
            .map(|moved| account_as_it_is(&accounts, user, moved.id))
            .transpose()?;
        Ok(Recorded {
            movement,
            investment: row.investment.clone(),
            account: account.map(|row| row.account.clone()),
        })
    }
}

#[async_trait]
impl InvestmentStore for FakeInvestmentStore {
    async fn list(&self, user: UserId) -> Result<Vec<Investment>, CapitalError> {
        self.outage.check()?;
        let mut investments: Vec<Investment> = lock(&self.rows)
            .iter()
            .filter(|row| row.is_active_of(user))
            .map(|row| row.investment.clone())
            .collect();
        investments.sort_by_key(|investment| (investment.created_at, investment.id));
        Ok(investments)
    }

    async fn among(
        &self,
        user: UserId,
        ids: &[InvestmentId],
    ) -> Result<Vec<Kept<Investment>>, CapitalError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        let own = rows.iter().filter(|row| row.user == user);
        let named = own.filter(|row| ids.contains(&row.investment.id));
        let kept = named.map(|row| Kept {
            record: row.investment.clone(),
            is_archived: row.archived_at.is_some(),
        });
        Ok(kept.collect())
    }

    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<InvestmentId, NewInvestment>,
        at: OffsetDateTime,
    ) -> Result<Made<Investment>, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let claim = ClaimId::from_uuid(attempt.id.as_uuid());
        let claims = &self.accounts.claims;
        if claims.is_repeat(user, claim, &attempt.sent)? {
            let row = investment_as_it_is(&rows, user, attempt.id)?;
            return Ok(Made::Repeat(row.investment.clone()));
        }
        let new = attempt.judged?;
        let active = rows.iter().filter(|row| row.is_active_of(user)).count();
        let all = rows.iter().filter(|row| row.user == user).count();
        limits::may_add_investment(active, all)?;
        let investment = new.open(at);
        rows.push(InvestmentRow {
            user,
            investment: investment.clone(),
            movements: Vec::new(),
            archived_at: None,
        });
        claims.keep(user, claim, attempt.sent);
        Ok(Made::First(investment))
    }

    async fn update(
        &self,
        user: UserId,
        id: InvestmentId,
        change: InvestmentChange,
        at: OffsetDateTime,
    ) -> Result<Investment, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let row = active_investment(&mut rows, user, id)?;
        row.investment = row.investment.clone().changed(change, at)?;
        Ok(row.investment.clone())
    }

    async fn archive(
        &self,
        user: UserId,
        id: InvestmentId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let row = active_investment(&mut rows, user, id)?;
        limits::may_archive_investment(row.investment.quantity)?;
        row.archived_at = Some(at);
        Ok(())
    }

    async fn record(
        &self,
        user: UserId,
        id: InvestmentId,
        attempt: Attempt<MovementId, Movement>,
        account: Option<NamedAccount>,
        at: OffsetDateTime,
    ) -> Result<Made<Recorded>, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let claim = ClaimId::from_uuid(attempt.id.as_uuid());
        let claims = &self.accounts.claims;
        if claims.is_repeat(user, claim, &attempt.sent)? {
            let recorded = self.recorded_as_it_is(&rows, user, id, attempt.id);
            return recorded.map(Made::Repeat);
        }
        let mut movement = attempt.judged?;
        let row = active_investment(&mut rows, user, id)?;
        limits::may_add_movement(row.movements.len(), claims.deleted(user, at))?;
        let mut movements = row.movements.clone();
        movements.push(movement);
        holding::replay(row.investment.class, &movements)?;
        let mut accounts = lock(&self.accounts.rows);
        let account = match account {
            Some(named) => {
                let currency = row.investment.currency;
                let active = active_of(&accounts, user);
                let (kept, after) =
                    movement_account::record(movement, named, currency, &active, at)?;
                movement = kept;
                Some(after)
            }
            None => None,
        };
        movements.pop();
        movements.push(movement);
        let investment = row.hold(movements, at)?;
        keep(&mut accounts, &account);
        claims.keep(user, claim, attempt.sent);
        Ok(Made::First(Recorded {
            movement,
            investment,
            account,
        }))
    }

    async fn delete(
        &self,
        user: UserId,
        id: InvestmentId,
        movement: MovementId,
        at: OffsetDateTime,
    ) -> Result<Unrecorded, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let row = active_investment(&mut rows, user, id)?;
        let mut rest = row.movements.clone();
        let index = rest.iter().position(|kept| kept.id() == movement);
        let gone = rest.remove(index.ok_or(CapitalError::MovementNotFound)?);
        holding::replay(row.investment.class, &rest)?;
        let mut accounts = lock(&self.accounts.rows);
        let account = match gone.account() {
            Some(moved) => {
                let held = account_as_it_is(&accounts, user, moved.id)?;
                let archived = held.archived_at.is_some();
                let held = held.account.clone();
                Some(movement_account::undo(&gone, held, archived, at)?)
            }
            None => None,
        };
        let investment = row.hold(rest, at)?;
        keep(&mut accounts, &account);
        let claim = ClaimId::from_uuid(movement.as_uuid());
        let claims = &self.accounts.claims;
        claims.delete(user, claim, at);
        Ok(Unrecorded {
            investment,
            account,
        })
    }

    async fn movements(
        &self,
        user: UserId,
        id: InvestmentId,
        limit: PageLimit,
        after: Option<MovementKey>,
    ) -> Result<Page<Movement>, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let mut read = active_investment(&mut rows, user, id)?.movements.clone();
        read.retain(|movement| after.is_none_or(|after| MovementKey::of(movement) < after));
        read.sort_by_key(|movement| Reverse(MovementKey::of(movement)));
        read.truncate(limit.get() as usize + 1);
        movement_key::page_of(read, limit)
    }
}

/// Markets' catalog: the instruments a test lists, each with its class and its currency.
#[derive(Debug, Default)]
pub struct FakeInstrumentCatalog {
    listed: Mutex<Vec<(InstrumentId, ListedInstrument)>>,
    pub outage: Outage,
}

impl FakeInstrumentCatalog {
    /// Lists a new instrument of `class` in `currency`, and answers its id.
    pub fn list(&self, class: AssetClass, currency: Currency) -> InstrumentId {
        let id = InstrumentId::generate();
        lock(&self.listed).push((id, ListedInstrument { class, currency }));
        id
    }

    /// Delists the instrument of `id`, as markets does with one that stops trading.
    pub fn delist(&self, id: InstrumentId) {
        lock(&self.listed).retain(|(listed, _)| *listed != id);
    }
}

#[async_trait]
impl InstrumentCatalog for FakeInstrumentCatalog {
    async fn listed(&self, id: InstrumentId) -> Result<Option<ListedInstrument>, CapitalError> {
        self.outage.check()?;
        let listed = lock(&self.listed);
        Ok(listed
            .iter()
            .find(|(listed, _)| *listed == id)
            .map(|(_, instrument)| *instrument))
    }
}

/// The investment's quantity at the close of the instrument it follows, or its stored value.
fn closing_value(investment: &Investment, closes: &[InstrumentClose]) -> Value {
    let mut closes = closes.iter();
    let close = closes.find(|close| Some(close.instrument) == investment.instrument);
    close
        .and_then(|close| holding::value(investment.quantity, close.price).ok())
        .unwrap_or(investment.value)
}

/// How many people the fake records in a batch: so few that a test needs no crowd to fill two.
const PEOPLE_A_BATCH: usize = 2;

/// A row of the table `capital_snapshots`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotRow {
    pub user: UserId,
    pub day: Date,
    pub class: AssetClass,
    pub currency: Currency,
    pub amount: Decimal,
}

/// The snapshots of what the other two fakes hold. Its people are those who ever held anything,
/// what they archived included, since the fakes keep no table of people.
#[derive(Debug, Default)]
pub struct FakeSnapshotStore {
    accounts: Arc<FakeAccountStore>,
    investments: Arc<FakeInvestmentStore>,
    rows: Mutex<Vec<SnapshotRow>>,
    pub outage: Outage,
}

impl FakeSnapshotStore {
    pub fn over(accounts: Arc<FakeAccountStore>, investments: Arc<FakeInvestmentStore>) -> Self {
        Self {
            accounts,
            investments,
            ..Self::default()
        }
    }

    /// Every row written so far, in the order it was.
    pub fn rows(&self) -> Vec<SnapshotRow> {
        lock(&self.rows).clone()
    }

    /// Writes a row as a past day's batch would have.
    pub fn put(&self, row: SnapshotRow) {
        lock(&self.rows).push(row);
    }

    fn people(&self) -> BTreeSet<UserId> {
        let mut people: BTreeSet<UserId> = lock(&self.accounts.rows)
            .iter()
            .map(|row| row.user)
            .collect();
        people.extend(lock(&self.investments.rows).iter().map(|row| row.user));
        people
    }

    /// The person's rows of `day`, one per class and currency they hold, at that day's closes.
    fn capital_of(&self, user: UserId, day: Date, closes: &[InstrumentClose]) -> Vec<SnapshotRow> {
        let mut held: Vec<(AssetClass, Currency, Decimal)> = lock(&self.accounts.rows)
            .iter()
            .filter(|row| row.is_active_of(user))
            .map(|row| &row.account)
            .map(|account| (AssetClass::Bank, account.currency, account.balance.amount()))
            .collect();
        held.extend(
            lock(&self.investments.rows)
                .iter()
                .filter(|row| row.is_active_of(user))
                .map(|row| &row.investment)
                .map(|held| {
                    (
                        held.class,
                        held.currency,
                        closing_value(held, closes).amount(),
                    )
                }),
        );
        let mut sums: Vec<SnapshotRow> = Vec::new();
        for (class, currency, amount) in held {
            match sums
                .iter_mut()
                .find(|sum| (sum.class, sum.currency) == (class, currency))
            {
                Some(sum) => sum.amount += amount,
                None => sums.push(SnapshotRow {
                    user,
                    day,
                    class,
                    currency,
                    amount,
                }),
            }
        }
        sums
    }
}

#[async_trait]
impl SnapshotStore for FakeSnapshotStore {
    async fn record(
        &self,
        day: Date,
        closes: &[InstrumentClose],
        after: Option<UserId>,
    ) -> Result<SnapshotBatch, CapitalError> {
        self.outage.check()?;
        let mut people: Vec<UserId> = self.people().into_iter().collect();
        people.retain(|person| after.is_none_or(|after| *person > after));
        people.truncate(PEOPLE_A_BATCH);
        let mut batch = SnapshotBatch {
            last: people.last().copied(),
            rows: 0,
            left_out: 0,
        };
        let mut rows = lock(&self.rows);
        for user in people {
            if rows.iter().any(|row| row.user == user && row.day == day) {
                continue;
            }
            let capital = self.capital_of(user, day, closes);
            if capital
                .iter()
                .any(|row| Money::checked_amount(row.amount).is_err())
            {
                batch.left_out += 1;
                continue;
            }
            batch.rows += capital.len() as u64;
            rows.extend(capital);
        }
        Ok(batch)
    }
}

/// Every fake, at the Unix epoch, and the module's use cases built on them.
pub struct Fakes {
    pub clock: Arc<FixedClock>,
    pub accounts: Arc<FakeAccountStore>,
    pub categories: Arc<FakeCategoryStore>,
    pub transactions: Arc<FakeTransactionStore>,
    pub transfers: Arc<FakeTransferStore>,
    pub repetitions: Arc<FakeRepetitionStore>,
    pub drafts: Arc<FakeDraftStore>,
    pub fingerprints: Arc<FakeFingerprints>,
    pub reading_limits: Arc<FakeReadingLimits>,
    pub zones: Arc<FakePersonZone>,
    pub investments: Arc<FakeInvestmentStore>,
    pub catalog: Arc<FakeInstrumentCatalog>,
    pub snapshots: Arc<FakeSnapshotStore>,
    pub closes: Arc<FakeDayCloses>,
    pub dashboard: Arc<FakeDashboardStore>,
    pub prices: Arc<FakeMarketPrices>,
    pub rates: Arc<FakeExchangeRates>,
}

impl Default for Fakes {
    fn default() -> Self {
        let accounts = Arc::<FakeAccountStore>::default();
        let categories = Arc::<FakeCategoryStore>::default();
        let zones = Arc::<FakePersonZone>::default();
        let transactions =
            FakeTransactionStore::over(accounts.clone(), categories.clone(), zones.clone());
        let transactions = Arc::new(transactions);
        let repetitions = Arc::new(FakeRepetitionStore::over(transactions.clone()));
        let transfers = Arc::new(FakeTransferStore::over(accounts.clone()));
        let drafts =
            FakeDraftStore::over(accounts.clone(), categories.clone(), transactions.clone());
        let investments = Arc::new(FakeInvestmentStore::over(accounts.clone()));
        let snapshots = FakeSnapshotStore::over(accounts.clone(), investments.clone());
        let snapshots = Arc::new(snapshots);
        let dashboard = FakeDashboardStore::over(
            accounts.clone(),
            investments.clone(),
            snapshots.clone(),
            transactions.clone(),
            transfers.clone(),
        );
        Self {
            clock: Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH)),
            accounts,
            categories,
            transactions,
            transfers,
            repetitions,
            drafts: Arc::new(drafts),
            fingerprints: Arc::default(),
            reading_limits: Arc::default(),
            zones,
            investments,
            catalog: Arc::default(),
            snapshots,
            closes: Arc::default(),
            dashboard: Arc::new(dashboard),
            prices: Arc::default(),
            rates: Arc::default(),
        }
    }
}

impl Fakes {
    /// Lists a new crypto in dollars, which an investment may then follow, and answers its id.
    pub fn list_coin(&self) -> InstrumentId {
        self.catalog.list(AssetClass::Crypto, Currency::USD)
    }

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

    pub fn list_categories(&self) -> ListCategories {
        ListCategories {
            categories: self.categories.clone(),
        }
    }

    pub fn create_category(&self) -> CreateCategory {
        CreateCategory {
            categories: self.categories.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn rename_category(&self) -> RenameCategory {
        RenameCategory {
            categories: self.categories.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn archive_category(&self) -> ArchiveCategory {
        ArchiveCategory {
            categories: self.categories.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn list_investments(&self) -> ListInvestments {
        ListInvestments {
            investments: self.investments.clone(),
            prices: self.prices.clone(),
        }
    }

    pub fn create_investment(&self) -> CreateInvestment {
        CreateInvestment {
            investments: self.investments.clone(),
            catalog: self.catalog.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn update_investment(&self) -> UpdateInvestment {
        UpdateInvestment {
            investments: self.investments.clone(),
            catalog: self.catalog.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn archive_investment(&self) -> ArchiveInvestment {
        ArchiveInvestment {
            investments: self.investments.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn record_movement(&self) -> RecordMovement {
        RecordMovement {
            investments: self.investments.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn delete_movement(&self) -> DeleteMovement {
        DeleteMovement {
            investments: self.investments.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn list_movements(&self) -> ListMovements {
        ListMovements {
            investments: self.investments.clone(),
        }
    }

    pub fn record_transaction(&self) -> RecordTransaction {
        RecordTransaction {
            transactions: self.transactions.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn edit_transaction(&self) -> EditTransaction {
        EditTransaction {
            transactions: self.transactions.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn delete_transaction(&self) -> DeleteTransaction {
        DeleteTransaction {
            transactions: self.transactions.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn list_repetitions(&self) -> ListRepetitions {
        ListRepetitions {
            repetitions: self.repetitions.clone(),
        }
    }

    pub fn change_repetition(&self) -> ChangeRepetition {
        ChangeRepetition {
            repetitions: self.repetitions.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn stop_repetition(&self) -> StopRepetition {
        StopRepetition {
            repetitions: self.repetitions.clone(),
        }
    }

    pub fn record_repetitions(&self) -> RecordRepetitions {
        RecordRepetitions {
            repetitions: self.repetitions.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn record_transfer(&self) -> RecordTransfer {
        RecordTransfer {
            transfers: self.transfers.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn delete_transfer(&self) -> DeleteTransfer {
        DeleteTransfer {
            transfers: self.transfers.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn list_transfers(&self) -> ListTransfers {
        ListTransfers {
            transfers: self.transfers.clone(),
        }
    }

    pub fn keep_reading(&self) -> KeepReading {
        KeepReading {
            drafts: self.drafts.clone(),
            fingerprints: self.fingerprints.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn read_receipt(&self) -> ReadReceipt {
        ReadReceipt {
            limits: self.reading_limits.clone(),
            keep: self.keep_reading(),
        }
    }

    pub fn list_drafts(&self) -> ListDrafts {
        ListDrafts {
            drafts: self.drafts.clone(),
        }
    }

    pub fn get_draft(&self) -> GetDraft {
        GetDraft {
            drafts: self.drafts.clone(),
        }
    }

    pub fn confirm_draft(&self) -> ConfirmDraft {
        ConfirmDraft {
            drafts: self.drafts.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn discard_draft(&self) -> DiscardDraft {
        DiscardDraft {
            drafts: self.drafts.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn expire_drafts(&self) -> ExpireDrafts {
        ExpireDrafts {
            drafts: self.drafts.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn list_transactions(&self) -> ListTransactions {
        ListTransactions {
            transactions: self.transactions.clone(),
            zones: self.zones.clone(),
        }
    }

    pub fn get_month(&self) -> GetMonth {
        GetMonth {
            flows: self.transactions.clone(),
            zones: self.zones.clone(),
            rates: self.rates.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_spending(&self) -> GetSpending {
        GetSpending {
            flows: self.transactions.clone(),
            zones: self.zones.clone(),
            rates: self.rates.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_places(&self) -> GetPlaces {
        GetPlaces {
            accounts: self.accounts.clone(),
            investments: self.investments.clone(),
            prices: self.prices.clone(),
        }
    }

    pub fn get_place_currencies(&self) -> GetPlaceCurrencies {
        GetPlaceCurrencies {
            accounts: self.accounts.clone(),
            investments: self.investments.clone(),
        }
    }

    pub fn convert_sums(&self) -> ConvertSums {
        ConvertSums {
            rates: self.rates.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_dashboard(&self) -> GetDashboard {
        GetDashboard {
            store: self.dashboard.clone(),
            prices: self.prices.clone(),
            rates: self.rates.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn record_snapshots(&self) -> RecordSnapshots {
        RecordSnapshots {
            closes: self.closes.clone(),
            snapshots: self.snapshots.clone(),
        }
    }
}
