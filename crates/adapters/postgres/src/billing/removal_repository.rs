//! `RemovalStore` on `barras.billing_removals` (BAR-54 plan R11). The rows come from the purge of an
//! account, in its own transaction (`identity::DeletionRepository`).

use async_trait::async_trait;
use barras_billing::domain::customer::CustomerId;
use barras_billing::domain::errors::BillingError;
use barras_billing::ports::RemovalStore;
use sqlx::PgPool;

use super::{customer_id, database};
use crate::Pools;

/// The customers to delete at RevenueCat.
#[derive(Debug, Clone)]
pub struct RemovalRepository {
    pool: PgPool,
}

impl RemovalRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl RemovalStore for RemovalRepository {
    async fn pending(
        &self,
        after: Option<CustomerId>,
        limit: u16,
    ) -> Result<Vec<CustomerId>, BillingError> {
        let ids = sqlx::query_scalar!(
            "SELECT customer_id FROM barras.billing_removals
             WHERE $1::uuid IS NULL OR customer_id > $1
             ORDER BY customer_id
             LIMIT $2",
            after.map(|after| after.expose()),
            i64::from(limit),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        ids.into_iter()
            .map(|id| Ok(customer_id(id, "billing_removals")?))
            .collect()
    }

    async fn forget(&self, customer: CustomerId) -> Result<(), BillingError> {
        sqlx::query!(
            "DELETE FROM barras.billing_removals WHERE customer_id = $1",
            customer.expose(),
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }
}
