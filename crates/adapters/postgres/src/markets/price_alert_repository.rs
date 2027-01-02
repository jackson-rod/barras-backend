//! `PriceAlertStore` on `barras.price_alerts`, on the primary pool: a person reads their alerts right
//! after a write, and the lock that holds them to the limits must be taken where the writes land.
//! Every statement names the person's id, so that no one reaches another's.
//!
//! A write takes its locks in the order of `claims`: the person, the claim, the lock that counts
//! what they have of Pro's tracker, then the alert's row, which alone the job that fires it takes.

use async_trait::async_trait;
use barras_kernel::UserId;
use barras_kernel::claim::RecordKind;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_markets::domain::claim::{Attempt, Made};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::market_number::MarketPrice;
use barras_markets::domain::price_alert::{
    AlertCounts, AlertLevel, AlertState, NewPriceAlert, PriceAlert, PriceAlertId, may_add, may_wait,
};
use barras_markets::ports::PriceAlertStore;
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::instrument_repository::InstrumentRow;
use super::{database, unreadable};
use crate::Pools;
use crate::claims::{Claimed, claiming, deleted, deleting};
use crate::person_lock::{Namespace, lock_person, step_holding};

/// The table the repository holds, as its unreadable rows name it.
const TABLE: &str = "price_alerts";

/// Each person's price alerts.
#[derive(Debug, Clone)]
pub struct MarketsPriceAlertRepository {
    pool: PgPool,
}

impl MarketsPriceAlertRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

/// An alert with its instrument.
struct AlertRow {
    alert_id: Uuid,
    price: Decimal,
    direction: String,
    fired_at: Option<OffsetDateTime>,
    id: Uuid,
    symbol: String,
    name: String,
    class: String,
    currency: String,
    onboarding_code: Option<String>,
}

impl TryFrom<AlertRow> for PriceAlert {
    type Error = MarketsError;

    fn try_from(row: AlertRow) -> Result<Self, MarketsError> {
        let instrument = InstrumentRow {
            id: row.id,
            symbol: row.symbol,
            name: row.name,
            class: row.class,
            currency: row.currency,
            onboarding_code: row.onboarding_code,
        };
        Ok(Self {
            id: PriceAlertId::from_uuid(row.alert_id),
            instrument: instrument.try_into()?,
            level: AlertLevel {
                price: MarketPrice::new(row.price).map_err(|_| unreadable(TABLE))?,
                direction: fixed_code::read(&row.direction).map_err(|_| unreadable(TABLE))?,
            },
            fired_at: row.fired_at,
        })
    }
}

/// The person's alerts, the newest first, or the one of `id` alone.
async fn read(
    from: impl PgExecutor<'_>,
    user: UserId,
    id: Option<PriceAlertId>,
) -> Result<Vec<PriceAlert>, MarketsError> {
    // With no limit of its own: `create` keeps a person to theirs.
    let rows = sqlx::query_as!(
        AlertRow,
        r#"SELECT alert.id AS alert_id, alert.price, alert.direction, alert.fired_at,
                  instrument.id, instrument.symbol, instrument.name, instrument.class,
                  instrument.currency, instrument.onboarding_code
           FROM barras.price_alerts AS alert
           JOIN barras.instruments AS instrument ON instrument.id = alert.instrument_id
           WHERE alert.user_id = $1 AND ($2::uuid IS NULL OR alert.id = $2)
           ORDER BY alert.created_at DESC, alert.id DESC"#,
        user.as_uuid(),
        id.map(|id| id.as_uuid()),
    )
    .fetch_all(from)
    .await
    .map_err(database)?;
    rows.into_iter().map(PriceAlert::try_from).collect()
}

async fn find(
    from: impl PgExecutor<'_>,
    user: UserId,
    id: PriceAlertId,
) -> Result<PriceAlert, MarketsError> {
    let found = read(from, user, Some(id)).await?.pop();
    found.ok_or(MarketsError::AlertNotFound)
}

/// How many alerts the person has waiting, the one of `id` aside, and how many in all, for a step
/// that holds their lock.
async fn count(
    step: &mut PgConnection,
    user: UserId,
    id: PriceAlertId,
) -> Result<(usize, usize), MarketsError> {
    let counted = sqlx::query!(
        r#"SELECT count(*) FILTER (WHERE state = $3 AND id <> $2) AS "waiting!",
                  count(*) AS "kept!"
           FROM barras.price_alerts WHERE user_id = $1"#,
        user.as_uuid(),
        id.as_uuid(),
        AlertState::Waiting.code(),
    )
    .fetch_one(step)
    .await
    .map_err(database)?;
    let size = |count| usize::try_from(count).map_err(|_| unreadable(TABLE));
    Ok((size(counted.waiting)?, size(counted.kept)?))
}

/// Refuses the alert of `id` unless the person may make another, and keeps every other write that
/// counts theirs out until the step ends.
async fn make_room(
    step: &mut PgConnection,
    user: UserId,
    id: PriceAlertId,
    at: OffsetDateTime,
) -> Result<(), MarketsError> {
    lock_person(step, Namespace::StockTracker, user)
        .await
        .map_err(database)?;
    let (waiting, kept) = count(step, user, id).await?;
    may_add(AlertCounts {
        waiting,
        kept,
        deleted: deleted(step, user, at).await?,
    })
}

#[async_trait]
impl PriceAlertStore for MarketsPriceAlertRepository {
    async fn list(&self, user: UserId) -> Result<Vec<PriceAlert>, MarketsError> {
        read(&self.pool, user, None).await
    }

    async fn find(&self, user: UserId, id: PriceAlertId) -> Result<PriceAlert, MarketsError> {
        find(&self.pool, user, id).await
    }

    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<PriceAlertId, NewPriceAlert>,
        at: OffsetDateTime,
    ) -> Result<Made<PriceAlert>, MarketsError> {
        let Attempt { id, sent, judged } = attempt;
        let mut step = match claiming(&self.pool, user, &[(id.as_uuid(), &sent)]).await? {
            Claimed::First(step) => step,
            Claimed::Repeat(mut step) => {
                return find(&mut *step, user, id).await.map(Made::Repeat);
            }
        };
        let NewPriceAlert { instrument, level } = judged?;
        make_room(&mut step, user, id, at).await?;
        sqlx::query!(
            "INSERT INTO barras.price_alerts (id, user_id, instrument_id, price, direction, state, \
                 turned_on_at, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $7, $7)",
            id.as_uuid(),
            user.as_uuid(),
            instrument.id.as_uuid(),
            level.price.decimal(),
            level.direction.code(),
            AlertState::Waiting.code(),
            at,
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        step.commit().await.map_err(database)?;
        Ok(Made::First(PriceAlert {
            id,
            instrument,
            level,
            fired_at: None,
        }))
    }

    async fn turn_on(
        &self,
        user: UserId,
        id: PriceAlertId,
        level: AlertLevel,
        at: OffsetDateTime,
    ) -> Result<PriceAlert, MarketsError> {
        let (mut step, _) = step_holding(&self.pool, user).await.map_err(database)?;
        lock_person(&mut step, Namespace::StockTracker, user)
            .await
            .map_err(database)?;
        let changed = sqlx::query!(
            "UPDATE barras.price_alerts \
             SET price = $3, direction = $4, state = $5, turned_on_at = $6, fired_at = NULL, \
                 updated_at = $6 \
             WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
            level.price.decimal(),
            level.direction.code(),
            AlertState::Waiting.code(),
            at,
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        if changed.rows_affected() == 0 {
            return Err(MarketsError::AlertNotFound);
        }
        // The step dropped leaves the alert as it was.
        let (others, _) = count(&mut step, user, id).await?;
        may_wait(others)?;
        let alert = find(&mut *step, user, id).await?;
        step.commit().await.map_err(database)?;
        Ok(alert)
    }

    async fn delete(
        &self,
        user: UserId,
        id: PriceAlertId,
        at: OffsetDateTime,
    ) -> Result<(), MarketsError> {
        let ids = [id.as_uuid()];
        let mut step = deleting(&self.pool, user, RecordKind::PriceAlert, &ids, at).await?;
        let gone = sqlx::query!(
            "DELETE FROM barras.price_alerts WHERE id = $1 AND user_id = $2",
            id.as_uuid(),
            user.as_uuid(),
        )
        .execute(&mut *step)
        .await
        .map_err(database)?;
        // The step dropped leaves no claim of an alert that was not there.
        if gone.rows_affected() == 0 {
            return Err(MarketsError::AlertNotFound);
        }
        step.commit().await.map_err(database)
    }
}
