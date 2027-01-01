//! The fakes of the job that fires the price alerts: the alerts reached, whose plan includes them and
//! the notices sent.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::{Currency, FixedClock, UserId};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};

use super::Outage;
use super::market_data::lock;
use crate::domain::errors::MarketsError;
use crate::domain::market_number::MarketPrice;
use crate::domain::price_alert::PriceAlertId;
use crate::domain::reached_alert::ReachedAlert;
use crate::ports::{AlertNotices, NoticesSent, ReachedAlertStore, TrackerPlans};

const TURNED_ON: OffsetDateTime = datetime!(2027-01-01 11:00 UTC);

/// The alert numbered `n`, of the person numbered so, at 100,000 dollars of Bitcoin. Those of a lower
/// number were turned on first.
pub fn reached_alert(n: u32) -> ReachedAlert {
    let id = format!("01900000-0000-7000-8000-{n:012}");
    ReachedAlert {
        id: PriceAlertId::parse(&id).expect("a valid id"),
        user: UserId::parse(&id).expect("a valid id"),
        turned_on_at: TURNED_ON + Duration::milliseconds(n.into()),
        name: "Bitcoin".to_owned(),
        price: MarketPrice::parse("100000").expect("a valid price"),
        currency: Currency::USD,
    }
}

/// The waiting alerts that were reached.
#[derive(Debug)]
pub struct FakeReachedAlerts {
    waiting: Mutex<Vec<ReachedAlert>>,
    turned_on_once_read: Mutex<Option<PriceAlertId>>,
    pub clock: Arc<FixedClock>,
    pub outage: Outage,
}

impl FakeReachedAlerts {
    pub fn of(alerts: Vec<ReachedAlert>) -> Self {
        Self {
            waiting: Mutex::new(alerts),
            turned_on_once_read: Mutex::default(),
            clock: Arc::new(FixedClock::new(datetime!(2027-01-01 12:00 UTC))),
            outage: Outage::default(),
        }
    }

    /// One more alert was reached.
    pub fn reach(&self, alert: ReachedAlert) {
        lock(&self.waiting).push(alert);
    }

    /// The person of `id` turns it on again right after the next read.
    pub fn turn_on_once_read(&self, id: PriceAlertId) {
        *lock(&self.turned_on_once_read) = Some(id);
    }

    /// How many still wait.
    pub fn waiting(&self) -> usize {
        lock(&self.waiting).len()
    }
}

#[async_trait]
impl ReachedAlertStore for FakeReachedAlerts {
    async fn reached(&self, now: OffsetDateTime) -> Result<Vec<ReachedAlert>, MarketsError> {
        self.outage.check()?;
        let mut waiting = lock(&self.waiting);
        waiting.sort_by_key(|alert| (alert.turned_on_at, alert.id));
        let read = waiting.clone();
        let turned_on = lock(&self.turned_on_once_read).take();
        for alert in waiting.iter_mut() {
            if Some(alert.id) == turned_on {
                alert.turned_on_at = now;
            }
        }
        Ok(read)
    }

    async fn fire(
        &self,
        alerts: &[ReachedAlert],
        _: OffsetDateTime,
    ) -> Result<Vec<PriceAlertId>, MarketsError> {
        self.outage.check()?;
        let asked: HashSet<_> = alerts
            .iter()
            .map(|alert| (alert.id, alert.turned_on_at))
            .collect();
        let fired = lock(&self.waiting)
            .extract_if(.., |alert| asked.contains(&(alert.id, alert.turned_on_at)))
            .map(|alert| alert.id)
            .collect();
        Ok(fired)
    }
}

/// The people whose plan includes the tracker.
#[derive(Debug, Default)]
pub struct FakeTrackerPlans {
    on_pro: HashSet<UserId>,
    asked: Mutex<Vec<usize>>,
    pub outage: Outage,
}

impl FakeTrackerPlans {
    pub fn of(users: impl IntoIterator<Item = UserId>) -> Self {
        Self {
            on_pro: users.into_iter().collect(),
            ..Self::default()
        }
    }

    /// Of how many people each call asked.
    pub fn asked(&self) -> Vec<usize> {
        lock(&self.asked).clone()
    }
}

#[async_trait]
impl TrackerPlans for FakeTrackerPlans {
    async fn with_the_tracker(
        &self,
        users: &HashSet<UserId>,
    ) -> Result<HashSet<UserId>, MarketsError> {
        self.outage.check()?;
        lock(&self.asked).push(users.len());
        Ok(&self.on_pro & users)
    }
}

/// What the fake answers for each notice.
#[derive(Debug, Default, Clone, Copy)]
enum Answer {
    #[default]
    Sent,
    Silent,
    Failed(&'static str),
}

/// The notices sent, a list for each batch.
#[derive(Debug, Default)]
pub struct FakeAlertNotices {
    sent: Mutex<Vec<Vec<ReachedAlert>>>,
    answer: Mutex<Answer>,
}

impl FakeAlertNotices {
    pub fn sent(&self) -> Vec<Vec<ReachedAlert>> {
        lock(&self.sent).clone()
    }

    /// Every notice fails from now on, with `code`.
    pub fn fail_with(&self, code: &'static str) {
        *lock(&self.answer) = Answer::Failed(code);
    }

    /// Everybody has turned the kind off.
    pub fn silence(&self) {
        *lock(&self.answer) = Answer::Silent;
    }
}

#[async_trait]
impl AlertNotices for FakeAlertNotices {
    async fn send(&self, alerts: &[ReachedAlert]) -> NoticesSent {
        lock(&self.sent).push(alerts.to_vec());
        let count = alerts.len();
        match *lock(&self.answer) {
            Answer::Sent => NoticesSent {
                sent: count,
                ..NoticesSent::default()
            },
            Answer::Silent => NoticesSent {
                silent: count,
                ..NoticesSent::default()
            },
            Answer::Failed(code) => NoticesSent {
                failed: BTreeMap::from([(code, count)]),
                ..NoticesSent::default()
            },
        }
    }
}
