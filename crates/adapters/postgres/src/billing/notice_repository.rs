//! `NoticeStore` on `barras.subscription_events` (BAR-54 plan R8).

use async_trait::async_trait;
use barras_billing::domain::errors::BillingError;
use barras_billing::domain::external_text::{NoticeId, NoticeKind};
use barras_billing::ports::NoticeStore;
use sqlx::PgPool;
use time::OffsetDateTime;

use super::database;
use crate::Pools;

/// The notices handled.
#[derive(Debug, Clone)]
pub struct NoticeRepository {
    pool: PgPool,
}

impl NoticeRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl NoticeStore for NoticeRepository {
    async fn is_handled(&self, id: &NoticeId) -> Result<bool, BillingError> {
        sqlx::query_scalar!(
            r#"SELECT EXISTS (
                   SELECT FROM barras.subscription_events WHERE notice_id = $1
               ) AS "handled!""#,
            id.as_str(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)
    }

    async fn keep(
        &self,
        id: &NoticeId,
        kind: &NoticeKind,
        at: OffsetDateTime,
    ) -> Result<(), BillingError> {
        sqlx::query!(
            "INSERT INTO barras.subscription_events (notice_id, kind, handled_at)
             VALUES ($1, $2, $3)
             ON CONFLICT (notice_id) DO NOTHING",
            id.as_str(),
            kind.as_str(),
            at,
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn prune(&self, before: OffsetDateTime) -> Result<u64, BillingError> {
        let pruned = sqlx::query!(
            "DELETE FROM barras.subscription_events WHERE handled_at < $1",
            before,
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(pruned.rows_affected())
    }
}
