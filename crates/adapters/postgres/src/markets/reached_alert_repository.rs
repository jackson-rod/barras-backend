//! `ReachedAlertStore` on `barras.price_alerts` and the minutes of `barras.market_bars`, on the
//! primary pool: the job reads what the feed wrote 10 seconds before (BAR-57 plan R6, R7, R9).

use async_trait::async_trait;
use barras_kernel::{Currency, UserId};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::market_number::MarketPrice;
use barras_markets::domain::price_alert::PriceAlertId;
use barras_markets::domain::reached_alert::{LOOKED_BACK_MINUTES, ReachedAlert};
use barras_markets::ports::ReachedAlertStore;
use rust_decimal::Decimal;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::{database, unreadable};
use crate::Pools;

/// The alerts of everybody, for the job that fires them.
#[derive(Debug, Clone)]
pub struct MarketsReachedAlertRepository {
    pool: PgPool,
}

impl MarketsReachedAlertRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

struct ReachedRow {
    id: Uuid,
    user_id: Uuid,
    turned_on_at: OffsetDateTime,
    name: String,
    price: Decimal,
    currency: String,
}

impl TryFrom<ReachedRow> for ReachedAlert {
    type Error = MarketsError;

    fn try_from(row: ReachedRow) -> Result<Self, MarketsError> {
        Ok(Self {
            id: PriceAlertId::from_uuid(row.id),
            user: UserId::from_uuid(row.user_id),
            turned_on_at: row.turned_on_at,
            name: row.name,
            price: MarketPrice::new(row.price).map_err(|_| unreadable("price_alerts"))?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable("instruments"))?,
        })
    }
}

/// The ids of `alerts` and when each was turned on, by which a write finds them as they were read.
fn marks_of(alerts: &[ReachedAlert]) -> (Vec<Uuid>, Vec<OffsetDateTime>) {
    alerts
        .iter()
        .map(|alert| (alert.id.as_uuid(), alert.turned_on_at))
        .unzip()
}

#[async_trait]
impl ReachedAlertStore for MarketsReachedAlertRepository {
    async fn reached(&self, now: OffsetDateTime) -> Result<Vec<ReachedAlert>, MarketsError> {
        let newest = BarInterval::Minute.newest_start(now);
        let oldest = newest - Duration::minutes(i64::from(LOOKED_BACK_MINUTES) - 1);
        // `since` holds the extremes from each minute to now, a row for each minute, one without a bar
        // too, so that an alert finds its own by its first whole minute alone. The bars come from a
        // range of the primary key for each instrument: `OFFSET 0` keeps the planner from joining the
        // whole table instead. `state = 'waiting'` is written out, for the partial index.
        let rows = sqlx::query_as!(
            ReachedRow,
            r#"WITH awaited AS MATERIALIZED (
                   SELECT DISTINCT instrument_id FROM barras.price_alerts WHERE state = 'waiting'
               ),
               since AS MATERIALIZED (
                   SELECT awaited.instrument_id, minute.starts_at,
                          max(bar.high) OVER to_now AS high, min(bar.low) OVER to_now AS low
                   FROM awaited
                   CROSS JOIN generate_series($1::timestamptz, $2::timestamptz, '1 minute')
                       AS minute (starts_at)
                   LEFT JOIN (
                       SELECT awaited.instrument_id, bar.starts_at, bar.high, bar.low
                       FROM awaited
                       CROSS JOIN LATERAL (
                           SELECT starts_at, high, low FROM barras.market_bars
                           WHERE instrument_id = awaited.instrument_id AND interval = '1m'
                             AND starts_at BETWEEN $1 AND $2
                           OFFSET 0
                       ) AS bar
                   ) AS bar ON bar.instrument_id = awaited.instrument_id
                           AND bar.starts_at = minute.starts_at
                   WINDOW to_now AS (
                       PARTITION BY awaited.instrument_id ORDER BY minute.starts_at DESC
                   )
               )
               SELECT alert.id, alert.user_id, alert.turned_on_at, instrument.name, alert.price,
                      instrument.currency
               FROM barras.price_alerts AS alert
               JOIN since ON since.instrument_id = alert.instrument_id
                   AND since.starts_at = greatest(
                       $1,
                       -- The first minute that starts at or after it.
                       date_bin('1 minute', alert.turned_on_at + interval '59.999999 seconds',
                                timestamptz 'epoch')
                   )
               JOIN barras.instruments AS instrument ON instrument.id = alert.instrument_id
               WHERE alert.state = 'waiting'
                 AND ((alert.direction = 'above' AND since.high >= alert.price)
                      OR (alert.direction = 'below' AND since.low <= alert.price))
               ORDER BY alert.turned_on_at, alert.id"#,
            oldest,
            newest,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(ReachedAlert::try_from).collect()
    }

    async fn fire(
        &self,
        alerts: &[ReachedAlert],
        at: OffsetDateTime,
    ) -> Result<Vec<PriceAlertId>, MarketsError> {
        let (ids, times) = marks_of(alerts);
        // The lock reads the row again as the last write left it, so the two conditions hold of what
        // is marked, whatever was read before.
        let fired = sqlx::query_scalar!(
            "WITH held AS (
                 SELECT alert.id
                 FROM barras.price_alerts AS alert
                 JOIN UNNEST($1::uuid[], $2::timestamptz[]) AS read (id, turned_on_at)
                     ON read.id = alert.id AND read.turned_on_at = alert.turned_on_at
                 WHERE alert.state = 'waiting'
                 FOR NO KEY UPDATE OF alert SKIP LOCKED
             )
             UPDATE barras.price_alerts AS alert SET state = 'fired', fired_at = $3
             FROM held WHERE alert.id = held.id
             RETURNING alert.id",
            &ids,
            &times,
            at,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        Ok(fired.into_iter().map(PriceAlertId::from_uuid).collect())
    }

    async fn put_back(
        &self,
        alerts: &[ReachedAlert],
        fired_at: OffsetDateTime,
    ) -> Result<usize, MarketsError> {
        let (ids, times) = marks_of(alerts);
        let waiting = sqlx::query_scalar!(
            "WITH held AS (
                 SELECT alert.id
                 FROM barras.price_alerts AS alert
                 JOIN UNNEST($1::uuid[], $2::timestamptz[]) AS read (id, turned_on_at)
                     ON read.id = alert.id AND read.turned_on_at = alert.turned_on_at
                 WHERE alert.state = 'fired' AND alert.fired_at = $3
                 FOR NO KEY UPDATE OF alert SKIP LOCKED
             )
             UPDATE barras.price_alerts AS alert SET state = 'waiting', fired_at = NULL
             FROM held WHERE alert.id = held.id
             RETURNING alert.id",
            &ids,
            &times,
            fired_at,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        Ok(waiting.len())
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn row() -> ReachedRow {
        ReachedRow {
            id: Uuid::from_u128(1),
            user_id: Uuid::from_u128(2),
            turned_on_at: OffsetDateTime::UNIX_EPOCH,
            name: "Bitcoin".to_owned(),
            price: Decimal::new(900_005, 1),
            currency: "USD".to_owned(),
        }
    }

    #[test]
    fn a_row_is_the_alert_it_holds() {
        let alert = ReachedAlert::try_from(row()).unwrap();

        assert_eq!(
            alert,
            ReachedAlert {
                id: PriceAlertId::from_uuid(Uuid::from_u128(1)),
                user: UserId::from_uuid(Uuid::from_u128(2)),
                turned_on_at: OffsetDateTime::UNIX_EPOCH,
                name: "Bitcoin".to_owned(),
                price: MarketPrice::parse("90000.5").unwrap(),
                currency: Currency::USD,
            }
        );
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let spoil: [fn(&mut ReachedRow); 2] = [
            |row| row.price = Decimal::ZERO,
            |row| row.currency = "dollars".to_owned(),
        ];
        for spoil in spoil {
            let mut row = row();
            spoil(&mut row);

            let error = ReachedAlert::try_from(row).unwrap_err();

            assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
        }
    }
}
