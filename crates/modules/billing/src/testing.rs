//! Fakes of the module's ports, for its tests and for those of the crates that wire it.
#![allow(clippy::expect_used)] // test support: a broken fixture must stop the test at once

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use barras_kernel::{Clock, FixedClock, UserId};
use time::{Duration, OffsetDateTime};

use crate::application::{
    CustomerReader, GetCustomer, GetPlan, GetPlans, GetSubscription, HandleNotice, PruneNotices,
    RemoveCustomers, RenewSubscriptions, SyncSubscription,
};
use crate::domain::billing_switch::BillingSwitch;
use crate::domain::customer::{Customer, CustomerId};
use crate::domain::errors::BillingError;
use crate::domain::external_text::{NoticeId, NoticeKind, SubscriptionId};
use crate::domain::management_link::ManagementLink;
use crate::domain::next_read::next_read;
use crate::domain::reading::{self, CustomerAnswer, Decision, NewReading, Reading, TestPurchases};
use crate::domain::subscription::{PurchaseEnvironment, Store, Subscription, SubscriptionState};
use crate::ports::{
    CustomerIds, CustomerRemover, DueCursor, DueCustomer, Kept, NoticeSignatures, NoticeStore,
    PlanEvents, Removal, RemovalStore, SubscriptionSource, SubscriptionStore, SyncLimit,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock means another assertion failed already; the value is still whole.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The instant `hour` hours after the epoch, at which the fakes' clock starts.
pub fn at_hour(hour: i64) -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + Duration::hours(hour)
}

/// The id made of 16 times `byte`.
pub fn customer_id(byte: u8) -> CustomerId {
    CustomerId::from_random_bytes([byte; 16])
}

/// A paid subscription of the App Store that gives access and renews 30 days after the epoch.
pub fn subscription(id: &str) -> Subscription {
    Subscription {
        id: SubscriptionId::parse(id).expect("a valid id"),
        gives_access: true,
        ends_at: Some(at_hour(30 * 24)),
        renews: true,
        state: SubscriptionState::Active,
        store: Store::AppStore,
        environment: PurchaseEnvironment::Production,
        management_link: ManagementLink::parse("https://apps.apple.com/account/subscriptions").ok(),
    }
}

/// Whether a port answers. Down, it answers `Unavailable`.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    pub fn set(&self, down: bool) {
        self.0.store(down, Ordering::SeqCst);
    }

    fn check(&self) -> Result<(), BillingError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(BillingError::Unavailable("the fake is down".into()));
        }
        Ok(())
    }
}

#[derive(Debug)]
struct CustomerRow {
    id: CustomerId,
    reading: Option<Reading>,
    next_read_at: Option<OffsetDateTime>,
}

/// Postgres as the module sees it: the customers with their last reading, the notices handled and
/// the removals pending.
#[derive(Debug, Default)]
pub struct FakeDatabase {
    customers: Mutex<BTreeMap<UserId, CustomerRow>>,
    notices: Mutex<BTreeMap<NoticeId, (NoticeKind, OffsetDateTime)>>,
    removals: Mutex<Vec<CustomerId>>,
    pub outage: Outage,
}

impl FakeDatabase {
    /// The person's last reading.
    pub fn held(&self, user: UserId) -> Option<Reading> {
        lock(&self.customers).get(&user)?.reading.clone()
    }

    /// The notices kept, by id.
    pub fn notices(&self) -> Vec<(NoticeId, NoticeKind, OffsetDateTime)> {
        lock(&self.notices)
            .iter()
            .map(|(id, (kind, at))| (id.clone(), kind.clone(), *at))
            .collect()
    }

    /// Deletes the person, as the purge does: their random id waits to be removed at RevenueCat.
    pub fn delete(&self, user: UserId) {
        if let Some(row) = lock(&self.customers).remove(&user) {
            lock(&self.removals).push(row.id);
        }
    }

    pub fn removals(&self) -> Vec<CustomerId> {
        lock(&self.removals).clone()
    }
}

#[async_trait]
impl SubscriptionStore for FakeDatabase {
    async fn reading(&self, user: UserId) -> Result<Option<Reading>, BillingError> {
        self.outage.check()?;
        Ok(self.held(user))
    }

    async fn readings(&self, users: &[UserId]) -> Result<HashMap<UserId, Reading>, BillingError> {
        self.outage.check()?;
        Ok(users
            .iter()
            .filter_map(|user| Some((*user, self.held(*user)?)))
            .collect())
    }

    async fn customer(&self, user: UserId) -> Result<Option<Customer>, BillingError> {
        self.outage.check()?;
        let customers = lock(&self.customers);
        Ok(customers
            .get(&user)
            .map(|row| Customer { user, id: row.id }))
    }

    async fn keep_customer(
        &self,
        user: UserId,
        drawn: CustomerId,
        _now: OffsetDateTime,
    ) -> Result<CustomerId, BillingError> {
        self.outage.check()?;
        let mut customers = lock(&self.customers);
        let row = customers.entry(user).or_insert(CustomerRow {
            id: drawn,
            reading: None,
            next_read_at: None,
        });
        Ok(row.id)
    }

    async fn named(&self, names: &[CustomerId]) -> Result<Vec<Customer>, BillingError> {
        self.outage.check()?;
        Ok(lock(&self.customers)
            .iter()
            .filter(|(_, row)| names.contains(&row.id))
            .map(|(user, row)| Customer {
                user: *user,
                id: row.id,
            })
            .collect())
    }

    async fn keep(&self, customer: Customer, new: NewReading) -> Result<Kept, BillingError> {
        self.outage.check()?;
        let mut customers = lock(&self.customers);
        let Some(row) = customers.get_mut(&customer.user) else {
            return Ok(Kept::Gone);
        };
        let before = row.reading.clone();
        match (reading::decide(before.as_ref(), new), before) {
            (
                Decision::Replace {
                    reading,
                    next_read_at,
                },
                before,
            ) => {
                row.reading = Some(reading.clone());
                row.next_read_at = next_read_at;
                Ok(Kept::Replaced {
                    before,
                    after: reading,
                })
            }
            (Decision::KeepLater, Some(later)) => Ok(Kept::Later(later)),
            (Decision::KeepLater | Decision::Refuse, _) => Ok(Kept::Refused),
        }
    }

    async fn due(
        &self,
        now: OffsetDateTime,
        after: Option<DueCursor>,
        limit: u16,
    ) -> Result<Vec<DueCustomer>, BillingError> {
        self.outage.check()?;
        let mut due: Vec<DueCustomer> = lock(&self.customers)
            .iter()
            .filter_map(|(user, row)| {
                Some(DueCustomer {
                    customer: Customer {
                        user: *user,
                        id: row.id,
                    },
                    next_read_at: row.next_read_at?,
                })
            })
            .filter(|due| due.next_read_at <= now)
            .filter(|due| after.is_none_or(|after| (due.next_read_at, due.customer.user) > after))
            .collect();
        due.sort_by_key(|due| (due.next_read_at, due.customer.user));
        due.truncate(usize::from(limit));
        Ok(due)
    }

    async fn postpone(&self, due: DueCustomer, until: OffsetDateTime) -> Result<(), BillingError> {
        self.outage.check()?;
        if let Some(row) = lock(&self.customers).get_mut(&due.customer.user)
            && row.next_read_at == Some(due.next_read_at)
        {
            row.next_read_at = Some(until);
        }
        Ok(())
    }
}

#[async_trait]
impl NoticeStore for FakeDatabase {
    async fn is_handled(&self, id: &NoticeId) -> Result<bool, BillingError> {
        self.outage.check()?;
        Ok(lock(&self.notices).contains_key(id))
    }

    async fn keep(
        &self,
        id: &NoticeId,
        kind: &NoticeKind,
        at: OffsetDateTime,
    ) -> Result<(), BillingError> {
        self.outage.check()?;
        lock(&self.notices)
            .entry(id.clone())
            .or_insert_with(|| (kind.clone(), at));
        Ok(())
    }

    async fn prune(&self, before: OffsetDateTime) -> Result<u64, BillingError> {
        self.outage.check()?;
        let mut notices = lock(&self.notices);
        let held = notices.len();
        notices.retain(|_, (_, at)| *at >= before);
        Ok((held - notices.len()) as u64)
    }
}

#[async_trait]
impl RemovalStore for FakeDatabase {
    async fn pending(
        &self,
        after: Option<CustomerId>,
        limit: u16,
    ) -> Result<Vec<CustomerId>, BillingError> {
        self.outage.check()?;
        let mut pending = self.removals();
        pending.retain(|id| after.is_none_or(|after| *id > after));
        pending.sort();
        pending.truncate(usize::from(limit));
        Ok(pending)
    }

    async fn forget(&self, customer: CustomerId) -> Result<(), BillingError> {
        self.outage.check()?;
        lock(&self.removals).retain(|id| *id != customer);
        Ok(())
    }
}

/// RevenueCat. It knows nobody until told, and answers at once unless told how long it takes: it
/// moves the clock by that, and gives up once the time it was given has passed.
#[derive(Debug)]
pub struct FakeRevenueCat {
    clock: Arc<FixedClock>,
    answers: Mutex<HashMap<CustomerId, CustomerAnswer>>,
    failing: Mutex<HashSet<CustomerId>>,
    asked: Mutex<Vec<(CustomerId, StdDuration)>>,
    removed: Mutex<Vec<CustomerId>>,
    takes: Mutex<Duration>,
    pub outage: Outage,
}

impl FakeRevenueCat {
    fn new(clock: Arc<FixedClock>) -> Self {
        Self {
            clock,
            answers: Mutex::default(),
            failing: Mutex::default(),
            asked: Mutex::default(),
            removed: Mutex::default(),
            takes: Mutex::default(),
            outage: Outage::default(),
        }
    }

    pub fn answer(&self, customer: CustomerId, answer: CustomerAnswer) {
        lock(&self.answers).insert(customer, answer);
        lock(&self.failing).remove(&customer);
    }

    /// Makes it know the customer, with these subscriptions.
    pub fn know(&self, customer: CustomerId, subscriptions: Vec<Subscription>) {
        self.answer(customer, CustomerAnswer::Known(subscriptions));
    }

    /// Makes it fail for this customer alone, until it is told an answer.
    pub fn fail(&self, customer: CustomerId) {
        lock(&self.failing).insert(customer);
    }

    /// How long each answer takes from now on.
    pub fn take(&self, time: Duration) {
        *lock(&self.takes) = time;
    }

    /// Who was read, and in how long at most, in order.
    pub fn asked(&self) -> Vec<(CustomerId, StdDuration)> {
        lock(&self.asked).clone()
    }

    /// Who it was asked to delete, and so no longer knows the next time.
    pub fn removed(&self) -> Vec<CustomerId> {
        lock(&self.removed).clone()
    }

    fn respond(&self, customer: CustomerId, within: StdDuration) -> Result<(), BillingError> {
        self.outage.check()?;
        let takes = *lock(&self.takes);
        if takes > within {
            self.clock
                .advance(Duration::try_from(within).expect("a short time"));
            return Err(BillingError::Unavailable("no answer in time".into()));
        }
        self.clock.advance(takes);
        if lock(&self.failing).contains(&customer) {
            return Err(BillingError::Unavailable("no answer for this one".into()));
        }
        Ok(())
    }
}

#[async_trait]
impl SubscriptionSource for FakeRevenueCat {
    async fn read(
        &self,
        customer: CustomerId,
        within: StdDuration,
    ) -> Result<CustomerAnswer, BillingError> {
        lock(&self.asked).push((customer, within));
        self.respond(customer, within)?;
        let answer = lock(&self.answers).get(&customer).cloned();
        Ok(answer.unwrap_or(CustomerAnswer::Unknown))
    }
}

#[async_trait]
impl CustomerRemover for FakeRevenueCat {
    async fn remove(
        &self,
        customer: CustomerId,
        within: StdDuration,
    ) -> Result<Removal, BillingError> {
        self.respond(customer, within)?;
        let mut removed = lock(&self.removed);
        if removed.contains(&customer) {
            return Ok(Removal::Gone);
        }
        removed.push(customer);
        Ok(Removal::Asked)
    }
}

/// The person's channel: it keeps who was told.
#[derive(Debug, Default)]
pub struct FakePlanEvents(Mutex<Vec<UserId>>);

impl FakePlanEvents {
    pub fn sent(&self) -> Vec<UserId> {
        lock(&self.0).clone()
    }
}

#[async_trait]
impl PlanEvents for FakePlanEvents {
    async fn plan_changed(&self, user: UserId) {
        lock(&self.0).push(user);
    }
}

/// A limit that lets everybody through until it is told to refuse.
#[derive(Debug, Default)]
pub struct FakeSyncLimit {
    refusing: Mutex<Option<StdDuration>>,
    counted: Mutex<usize>,
    pub outage: Outage,
}

impl FakeSyncLimit {
    pub fn refuse(&self, retry_after: StdDuration) {
        *lock(&self.refusing) = Some(retry_after);
    }

    pub fn counted(&self) -> usize {
        *lock(&self.counted)
    }
}

#[async_trait]
impl SyncLimit for FakeSyncLimit {
    async fn sync(&self, _user: UserId) -> Result<(), BillingError> {
        self.outage.check()?;
        *lock(&self.counted) += 1;
        match *lock(&self.refusing) {
            Some(retry_after) => Err(BillingError::RateLimited { retry_after }),
            None => Ok(()),
        }
    }
}

/// Accepts one signature, whatever it signs.
#[derive(Debug, Default)]
pub struct FakeSignatures;

impl FakeSignatures {
    pub const RIGHT: &'static str = "signed by the fake";
}

impl NoticeSignatures for FakeSignatures {
    fn check(
        &self,
        _body: &[u8],
        signature: &str,
        _now: OffsetDateTime,
    ) -> Result<(), BillingError> {
        if signature == Self::RIGHT {
            Ok(())
        } else {
            Err(BillingError::NoticeRefused)
        }
    }
}

/// Draws `customer_id(200)`, then `customer_id(201)` and so on: far from those a test names.
#[derive(Debug, Default)]
pub struct FakeCustomerIds {
    drawn: Mutex<u8>,
    pub outage: Outage,
}

impl CustomerIds for FakeCustomerIds {
    fn draw(&self) -> Result<CustomerId, BillingError> {
        self.outage.check()?;
        let mut drawn = lock(&self.drawn);
        *drawn += 1;
        Ok(customer_id(199 + *drawn))
    }
}

/// Every port of the module, whose clock starts at the epoch, and its use cases on them.
#[derive(Debug)]
pub struct Fakes {
    pub clock: Arc<FixedClock>,
    pub database: Arc<FakeDatabase>,
    pub revenuecat: Arc<FakeRevenueCat>,
    pub events: Arc<FakePlanEvents>,
    pub limit: Arc<FakeSyncLimit>,
    pub signatures: Arc<FakeSignatures>,
    pub ids: Arc<FakeCustomerIds>,
    pub switch: BillingSwitch,
    pub test_purchases: TestPurchases,
}

impl Default for Fakes {
    fn default() -> Self {
        let clock = Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH));
        Self {
            database: Arc::default(),
            revenuecat: Arc::new(FakeRevenueCat::new(Arc::clone(&clock))),
            events: Arc::default(),
            limit: Arc::default(),
            signatures: Arc::default(),
            ids: Arc::default(),
            switch: BillingSwitch::On,
            test_purchases: TestPurchases::Drop,
            clock,
        }
    }
}

impl Fakes {
    /// A new person whose id at RevenueCat is `customer_id(byte)`, never read.
    pub fn customer(&self, byte: u8) -> Customer {
        let customer = Customer {
            user: UserId::generate(),
            id: customer_id(byte),
        };
        lock(&self.database.customers).insert(
            customer.user,
            CustomerRow {
                id: customer.id,
                reading: None,
                next_read_at: None,
            },
        );
        customer
    }

    /// Puts a reading of now in the store, as one before would have, and answers it.
    pub fn hold(&self, customer: Customer, subscriptions: Vec<Subscription>) -> Reading {
        let reading = Reading {
            started_at: self.clock.now(),
            subscriptions,
        };
        lock(&self.database.customers).insert(
            customer.user,
            CustomerRow {
                id: customer.id,
                next_read_at: next_read(&reading),
                reading: Some(reading.clone()),
            },
        );
        reading
    }

    pub fn reader(&self) -> CustomerReader {
        CustomerReader {
            store: self.database.clone(),
            source: self.revenuecat.clone(),
            test_purchases: self.test_purchases,
            clock: self.clock.clone(),
        }
    }

    pub fn get_plan(&self) -> GetPlan {
        GetPlan {
            store: self.database.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_plans(&self) -> GetPlans {
        GetPlans {
            store: self.database.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_subscription(&self) -> GetSubscription {
        GetSubscription {
            store: self.database.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_customer(&self) -> GetCustomer {
        GetCustomer {
            switch: self.switch,
            store: self.database.clone(),
            ids: self.ids.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn sync_subscription(&self) -> SyncSubscription {
        SyncSubscription {
            switch: self.switch,
            limit: self.limit.clone(),
            store: self.database.clone(),
            reader: Arc::new(self.reader()),
            events: self.events.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn handle_notice(&self) -> HandleNotice {
        HandleNotice {
            switch: self.switch,
            signatures: self.signatures.clone(),
            notices: self.database.clone(),
            store: self.database.clone(),
            reader: Arc::new(self.reader()),
            events: self.events.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn renew_subscriptions(&self) -> RenewSubscriptions {
        RenewSubscriptions {
            store: self.database.clone(),
            reader: self.reader(),
            clock: self.clock.clone(),
        }
    }

    pub fn remove_customers(&self) -> RemoveCustomers {
        RemoveCustomers {
            removals: self.database.clone(),
            remover: self.revenuecat.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn prune_notices(&self) -> PruneNotices {
        PruneNotices {
            notices: self.database.clone(),
            clock: self.clock.clone(),
        }
    }
}
