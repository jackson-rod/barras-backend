//! The fake of each person's price alerts.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use barras_kernel::UserId;
use barras_kernel::claim::FakeClaims;
use time::OffsetDateTime;

use super::Outage;
use super::market_data::lock;
use crate::domain::claim::{Attempt, Made};
use crate::domain::errors::MarketsError;
use crate::domain::price_alert::{
    AlertCounts, AlertLevel, AlertState, NewPriceAlert, PriceAlert, PriceAlertId, may_add, may_wait,
};
use crate::ports::PriceAlertStore;

/// The alerts in memory, in the order they were made.
#[derive(Debug, Default)]
pub struct FakePriceAlerts {
    alerts: Mutex<Vec<(UserId, PriceAlert)>>,
    pub claims: Arc<FakeClaims>,
    pub outage: Outage,
}

impl FakePriceAlerts {
    /// Marks the alert as fired, as the job of `barras-ingest` does.
    pub fn fire(&self, id: PriceAlertId, at: OffsetDateTime) {
        for (_, alert) in lock(&self.alerts).iter_mut() {
            if alert.id == id {
                alert.fired_at = Some(at);
            }
        }
    }

    /// The person's alerts, the newest first.
    fn of(&self, user: UserId) -> Vec<PriceAlert> {
        let alerts = lock(&self.alerts);
        let own = alerts.iter().rev().filter(|(of, _)| *of == user);
        own.map(|(_, alert)| alert.clone()).collect()
    }

    fn one(&self, user: UserId, id: PriceAlertId) -> Result<PriceAlert, MarketsError> {
        let own = self.of(user).into_iter().find(|alert| alert.id == id);
        own.ok_or(MarketsError::AlertNotFound)
    }
}

/// How many of the alerts wait, but the one of `id`.
fn waiting_beside(id: PriceAlertId, alerts: &[PriceAlert]) -> usize {
    let others = alerts.iter().filter(|alert| alert.id != id);
    others
        .filter(|alert| alert.state() == AlertState::Waiting)
        .count()
}

#[async_trait]
impl PriceAlertStore for FakePriceAlerts {
    async fn list(&self, user: UserId) -> Result<Vec<PriceAlert>, MarketsError> {
        self.outage.check()?;
        Ok(self.of(user))
    }

    async fn find(&self, user: UserId, id: PriceAlertId) -> Result<PriceAlert, MarketsError> {
        self.outage.check()?;
        self.one(user, id)
    }

    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<PriceAlertId, NewPriceAlert>,
        at: OffsetDateTime,
    ) -> Result<Made<PriceAlert>, MarketsError> {
        self.outage.check()?;
        let Attempt { id, sent, judged } = attempt;
        if self.claims.is_repeat(user, id.into(), &sent)? {
            return self.one(user, id).map(Made::Repeat);
        }
        let NewPriceAlert { instrument, level } = judged?;
        let own = self.of(user);
        may_add(AlertCounts {
            waiting: waiting_beside(id, &own),
            kept: own.len(),
            deleted: self.claims.deleted(user, at),
        })?;
        let alert = PriceAlert {
            id,
            instrument,
            level,
            fired_at: None,
        };
        lock(&self.alerts).push((user, alert.clone()));
        self.claims.keep(user, id.into(), sent);
        Ok(Made::First(alert))
    }

    async fn turn_on(
        &self,
        user: UserId,
        id: PriceAlertId,
        level: AlertLevel,
        _: OffsetDateTime,
    ) -> Result<PriceAlert, MarketsError> {
        self.outage.check()?;
        let on = PriceAlert {
            level,
            fired_at: None,
            ..self.one(user, id)?
        };
        may_wait(waiting_beside(id, &self.of(user)))?;
        let mut alerts = lock(&self.alerts);
        if let Some((_, alert)) = alerts.iter_mut().find(|(_, alert)| alert.id == id) {
            alert.clone_from(&on);
        }
        Ok(on)
    }

    async fn delete(
        &self,
        user: UserId,
        id: PriceAlertId,
        at: OffsetDateTime,
    ) -> Result<(), MarketsError> {
        self.outage.check()?;
        self.one(user, id)?;
        lock(&self.alerts).retain(|(_, alert)| alert.id != id);
        self.claims.delete(user, id.into(), at);
        Ok(())
    }
}
